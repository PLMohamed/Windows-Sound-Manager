//! Lock-free, preallocated buffers for the real-time audio path.
//!
//! [`AudioRing`] is a single-producer/single-consumer ring of interleaved
//! stereo `f32` frames. The producer and consumer share only atomic state and
//! never allocate after construction. When the consumer falls behind, the ring
//! keeps the newest frames, skips the overwritten oldest frames on the next
//! read, and counts both the dropped frames and the overrun event.
//!
//! [`bounded_channel`] provides the small bounded SPSC queue used for control
//! commands and events between the UI/control thread and the audio thread.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::format::INTERNAL_CHANNELS;

const CHANNELS: usize = INTERNAL_CHANNELS as usize;

struct RingInner {
    /// Stereo frames stored as packed `f32` bit patterns (left low, right high).
    samples: Box<[AtomicU64]>,
    mask: usize,
    capacity_frames: usize,
    /// Highest frame sequence published by the producer.
    published_write: AtomicU64,
    /// Highest frame sequence consumed or skipped by the consumer.
    read_seq: AtomicU64,
    /// Frames skipped by the consumer because the producer overwrote them.
    dropped_frames: AtomicU64,
    /// Number of reads that observed overwritten frames.
    overruns: AtomicU64,
}

/// Shared handle to a stereo SPSC frame ring.
///
/// Create one producer and one consumer per ring; multiple producers or
/// consumers are not supported. Dropping either side is safe; the remaining
/// side keeps operating on the allocated storage.
pub struct AudioRing {
    inner: Arc<RingInner>,
}

impl AudioRing {
    /// Allocates a ring holding at least `capacity_frames` stereo frames.
    ///
    /// The capacity is rounded up to a power of two for fast wraparound.
    #[must_use]
    pub fn new(capacity_frames: usize) -> Self {
        let capacity = capacity_frames.max(1).next_power_of_two();
        let samples = (0..capacity)
            .map(|_| AtomicU64::new(0))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            inner: Arc::new(RingInner {
                samples,
                mask: capacity - 1,
                capacity_frames: capacity,
                published_write: AtomicU64::new(0),
                read_seq: AtomicU64::new(0),
                dropped_frames: AtomicU64::new(0),
                overruns: AtomicU64::new(0),
            }),
        }
    }

    /// Creates the single producer handle.
    ///
    /// Call once; creating a second producer violates the SPSC contract.
    #[must_use]
    pub fn producer(&self) -> RingProducer {
        RingProducer {
            inner: Arc::clone(&self.inner),
            write_seq: self.inner.published_write.load(Ordering::Relaxed),
        }
    }

    /// Creates the single consumer handle.
    ///
    /// Call once; creating a second consumer violates the SPSC contract.
    #[must_use]
    pub fn consumer(&self) -> RingConsumer {
        RingConsumer {
            inner: Arc::clone(&self.inner),
            read_seq: self.inner.read_seq.load(Ordering::Relaxed),
        }
    }

    /// Actual capacity in stereo frames after rounding up to a power of two.
    #[must_use]
    pub fn capacity_frames(&self) -> usize {
        self.inner.capacity_frames
    }

    /// Frames currently buffered, clamped to the ring capacity.
    #[must_use]
    pub fn buffered_frames(&self) -> usize {
        let write = self.inner.published_write.load(Ordering::Acquire);
        let read = self.inner.read_seq.load(Ordering::Relaxed);
        let buffered = write.saturating_sub(read);
        usize::try_from(buffered)
            .unwrap_or(usize::MAX)
            .min(self.inner.capacity_frames)
    }

    /// Frames skipped because the producer overwrote them.
    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.inner.dropped_frames.load(Ordering::Relaxed)
    }

    /// Reads that observed overwritten (dropped) frames.
    #[must_use]
    pub fn overruns(&self) -> u64 {
        self.inner.overruns.load(Ordering::Relaxed)
    }
}

/// Producer half of an [`AudioRing`].
///
/// `push` takes `&mut self` because a single producer owns its write cursor.
pub struct RingProducer {
    inner: Arc<RingInner>,
    write_seq: u64,
}

impl RingProducer {
    /// Writes interleaved stereo frames into the ring.
    ///
    /// When the input exceeds the free space, the oldest frames are left in
    /// place to be overwritten; the consumer skips and counts them on its next
    /// read. If the input is larger than the ring capacity only the newest
    /// `capacity_frames()` frames are stored. A trailing odd sample is
    /// ignored. Returns the number of input frames processed.
    ///
    /// Runs on the audio thread: no allocation, locks, or logging.
    pub fn push(&mut self, frames: &[f32]) -> usize {
        let total_frames = frames.len() / CHANNELS;
        if total_frames == 0 {
            return 0;
        }

        let capacity = self.inner.capacity_frames;
        let mut source_frame = 0_usize;
        if total_frames > capacity {
            let skipped = total_frames - capacity;
            self.write_seq = self.write_seq.wrapping_add(skipped as u64);
            source_frame = skipped;
        }

        let frames_to_write = total_frames - source_frame;
        for offset in 0..frames_to_write {
            let sequence = self.write_seq.wrapping_add(offset as u64);
            let slot = (sequence as usize) & self.inner.mask;
            let input = &frames[(source_frame + offset) * CHANNELS..][..CHANNELS];
            let packed = u64::from(input[0].to_bits()) | (u64::from(input[1].to_bits()) << 32);
            self.inner.samples[slot].store(packed, Ordering::Relaxed);
        }

        self.write_seq = self.write_seq.wrapping_add(frames_to_write as u64);
        self.inner
            .published_write
            .store(self.write_seq, Ordering::Release);
        total_frames
    }

    /// Actual capacity in stereo frames.
    #[must_use]
    pub fn capacity_frames(&self) -> usize {
        self.inner.capacity_frames
    }

    /// Frames currently buffered between this producer and the consumer,
    /// clamped to the ring capacity. Reads only atomics.
    #[must_use]
    pub fn buffered_frames(&self) -> usize {
        let write = self.inner.published_write.load(Ordering::Acquire);
        let read = self.inner.read_seq.load(Ordering::Acquire);
        let available = write.saturating_sub(read);
        usize::try_from(available)
            .unwrap_or(usize::MAX)
            .min(self.inner.capacity_frames)
    }

    /// Frames skipped by the consumer because this producer overwrote them.
    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.inner.dropped_frames.load(Ordering::Relaxed)
    }

    /// Reads that observed overwritten frames.
    #[must_use]
    pub fn overruns(&self) -> u64 {
        self.inner.overruns.load(Ordering::Relaxed)
    }
}

/// Consumer half of an [`AudioRing`].
///
/// `pull` takes `&mut self` because a single consumer owns its read cursor.
pub struct RingConsumer {
    inner: Arc<RingInner>,
    read_seq: u64,
}

impl RingConsumer {
    /// Reads up to `output.len() / 2` stereo frames into `output`.
    ///
    /// If the producer wrapped past this consumer, the oldest overwritten
    /// frames are skipped first and counted. The remainder of `output` is left
    /// untouched; the return value is the number of frames written. A trailing
    /// odd sample in `output` is unused.
    ///
    /// Runs on the audio thread: no allocation, locks, or logging.
    pub fn pull(&mut self, output: &mut [f32]) -> usize {
        let output_frames = output.len() / CHANNELS;
        if output_frames == 0 {
            return 0;
        }

        let capacity = self.inner.capacity_frames as u64;
        let write = self.inner.published_write.load(Ordering::Acquire);
        let mut available = write.saturating_sub(self.read_seq);

        if available > capacity {
            let skip = available - capacity;
            self.read_seq = self.read_seq.wrapping_add(skip);
            self.inner.dropped_frames.fetch_add(skip, Ordering::Relaxed);
            self.inner.overruns.fetch_add(1, Ordering::Relaxed);
            self.inner.read_seq.store(self.read_seq, Ordering::Relaxed);
            available = capacity;
        }

        let frames = usize::try_from(available)
            .unwrap_or(usize::MAX)
            .min(output_frames);
        for frame in 0..frames {
            let sequence = self.read_seq.wrapping_add(frame as u64);
            let slot = (sequence as usize) & self.inner.mask;
            let packed = self.inner.samples[slot].load(Ordering::Relaxed);
            let destination = &mut output[frame * CHANNELS..][..CHANNELS];
            destination[0] = f32::from_bits(packed as u32);
            destination[1] = f32::from_bits((packed >> 32) as u32);
        }

        self.read_seq = self.read_seq.wrapping_add(frames as u64);
        self.inner.read_seq.store(self.read_seq, Ordering::Relaxed);
        frames
    }

    /// Actual capacity in stereo frames.
    #[must_use]
    pub fn capacity_frames(&self) -> usize {
        self.inner.capacity_frames
    }

    /// Frames currently buffered between the producer and this consumer,
    /// clamped to the ring capacity.
    ///
    /// Useful for ring-fill drift feedback on the render path: it only reads
    /// two atomics and never blocks.
    #[must_use]
    pub fn buffered_frames(&self) -> usize {
        let write = self.inner.published_write.load(Ordering::Acquire);
        let available = write.saturating_sub(self.read_seq);
        usize::try_from(available)
            .unwrap_or(usize::MAX)
            .min(self.inner.capacity_frames)
    }

    /// Frames skipped because the producer overwrote them.
    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.inner.dropped_frames.load(Ordering::Relaxed)
    }

    /// Reads that observed overwritten frames.
    #[must_use]
    pub fn overruns(&self) -> u64 {
        self.inner.overruns.load(Ordering::Relaxed)
    }
}

struct QueueInner<T: Copy> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    mask: usize,
    capacity: usize,
    /// Monotonic count of published writes (producer-owned).
    head: AtomicUsize,
    /// Monotonic count of consumed reads (consumer-owned).
    tail: AtomicUsize,
}

// SAFETY: `slots` is only written by the single producer for indices in
// `[head, head + capacity)` after observing the consumer's tail, and only read
// by the single consumer for indices in `[tail, head)` published with release
// ordering. `T: Copy` means elements have no destructor and can be moved out by
// value without leaving a value to drop.
unsafe impl<T: Copy + Send> Send for QueueInner<T> {}
// SAFETY: same SPSC ownership argument; shared references only touch atomics
// or the owned slot of the respective endpoint.
unsafe impl<T: Copy + Send> Sync for QueueInner<T> {}

/// Sending half of a bounded lock-free SPSC channel.
pub struct ChannelSender<T: Copy> {
    inner: Arc<QueueInner<T>>,
    head: usize,
}

impl<T: Copy> ChannelSender<T> {
    /// Tries to enqueue a value without blocking.
    ///
    /// Returns `false` when the channel is full; the value is not queued.
    /// Runs on the audio path safely: no allocation or locks.
    pub fn try_send(&mut self, value: T) -> bool {
        let tail = self.inner.tail.load(Ordering::Acquire);
        if self.head.wrapping_sub(tail) >= self.inner.capacity {
            return false;
        }
        let index = self.head & self.inner.mask;
        // SAFETY: the slot is free because fewer than `capacity` elements are
        // queued; only this sender writes to `slots` and it never touches a
        // slot still owned by the consumer.
        unsafe {
            (*self.inner.slots[index].get()).write(value);
        }
        self.head = self.head.wrapping_add(1);
        self.inner.head.store(self.head, Ordering::Release);
        true
    }

    /// Number of queued values, clamped to the channel capacity.
    #[must_use]
    pub fn len(&self) -> usize {
        let head = self.inner.head.load(Ordering::Relaxed);
        let tail = self.inner.tail.load(Ordering::Relaxed);
        head.wrapping_sub(tail).min(self.inner.capacity)
    }

    /// True when no value is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Actual capacity after rounding up to a power of two.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.inner.capacity
    }
}

/// Receiving half of a bounded lock-free SPSC channel.
pub struct ChannelReceiver<T: Copy> {
    inner: Arc<QueueInner<T>>,
    tail: usize,
}

impl<T: Copy> ChannelReceiver<T> {
    /// Tries to dequeue the oldest value without blocking.
    ///
    /// Runs on the audio path safely: no allocation or locks.
    pub fn try_recv(&mut self) -> Option<T> {
        let head = self.inner.head.load(Ordering::Acquire);
        if self.tail == head {
            return None;
        }
        let index = self.tail & self.inner.mask;
        // SAFETY: the producer published this slot with release ordering, only
        // this consumer reads it, and `T: Copy` allows reading by value.
        let value = unsafe { (*self.inner.slots[index].get()).assume_init_read() };
        self.tail = self.tail.wrapping_add(1);
        self.inner.tail.store(self.tail, Ordering::Release);
        Some(value)
    }

    /// Number of queued values, clamped to the channel capacity.
    #[must_use]
    pub fn len(&self) -> usize {
        let head = self.inner.head.load(Ordering::Relaxed);
        let tail = self.inner.tail.load(Ordering::Relaxed);
        head.wrapping_sub(tail).min(self.inner.capacity)
    }

    /// True when no value is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Actual capacity after rounding up to a power of two.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.inner.capacity
    }
}

/// Creates a bounded lock-free SPSC channel with at least `capacity` slots.
///
/// The capacity is rounded up to a power of two. The queue drops nothing:
/// [`ChannelSender::try_send`] reports a full queue instead.
#[must_use]
pub fn bounded_channel<T: Copy + Send + 'static>(
    capacity: usize,
) -> (ChannelSender<T>, ChannelReceiver<T>) {
    let capacity = capacity.max(1).next_power_of_two();
    let slots = (0..capacity)
        .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let inner = Arc::new(QueueInner {
        slots,
        mask: capacity - 1,
        capacity,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    });
    (
        ChannelSender {
            inner: Arc::clone(&inner),
            head: 0,
        },
        ChannelReceiver { inner, tail: 0 },
    )
}

#[cfg(test)]
mod tests {
    use super::{AudioRing, bounded_channel};

    fn stereo_frame(value: f32) -> [f32; 2] {
        [value, -value]
    }

    #[test]
    fn ring_round_trips_frames() {
        let ring = AudioRing::new(8);
        let mut producer = ring.producer();
        let mut consumer = ring.consumer();

        let input = [0.25, -0.25, 0.5, -0.5];
        assert_eq!(producer.push(&input), 2);
        assert_eq!(ring.buffered_frames(), 2);

        let mut output = [0.0; 4];
        assert_eq!(consumer.pull(&mut output), 2);
        assert_eq!(output, input);
        assert_eq!(ring.buffered_frames(), 0);
        assert_eq!(consumer.pull(&mut output), 0);
    }

    #[test]
    fn ring_rounds_capacity_to_a_power_of_two() {
        let ring = AudioRing::new(5);
        assert_eq!(ring.capacity_frames(), 8);
        assert_eq!(ring.producer().capacity_frames(), 8);
        assert_eq!(ring.consumer().capacity_frames(), 8);
    }

    #[test]
    fn ring_wraps_around_preserving_order() {
        let ring = AudioRing::new(4);
        let mut producer = ring.producer();
        let mut consumer = ring.consumer();

        for cycle in 0..20_u32 {
            let base = cycle as f32;
            let input = [
                base + 0.1,
                base + 0.2,
                base + 0.3,
                base + 0.4,
                base + 0.5,
                base + 0.6,
            ];
            let mut output = [0.0; 6];
            assert_eq!(producer.push(&input), 3);
            assert_eq!(consumer.pull(&mut output), 3);
            assert_eq!(output, input);
        }
        assert_eq!(ring.dropped_frames(), 0);
        assert_eq!(ring.overruns(), 0);
    }

    #[test]
    fn ring_pull_returns_partial_frame_count() {
        let ring = AudioRing::new(4);
        let mut producer = ring.producer();
        let mut consumer = ring.consumer();

        let input = [1.0, -1.0, 2.0, -2.0, 3.0, -3.0];
        assert_eq!(producer.push(&input), 3);

        let mut small = [0.0; 4];
        assert_eq!(consumer.pull(&mut small), 2);
        assert_eq!(small, [1.0, -1.0, 2.0, -2.0]);

        let mut rest = [0.0; 4];
        assert_eq!(consumer.pull(&mut rest), 1);
        assert_eq!(rest[..2], [3.0, -3.0]);
    }

    #[test]
    fn ring_overflow_drops_oldest_and_counts() {
        let ring = AudioRing::new(4);
        let mut producer = ring.producer();
        let mut consumer = ring.consumer();

        // Push 4 frames, then 2 more; the first 2 are overwritten.
        let first = [0.0, 0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0];
        assert_eq!(producer.push(&first), 4);
        let second = [4.0, -4.0, 5.0, -5.0];
        assert_eq!(producer.push(&second), 2);

        let mut output = [0.0; 8];
        assert_eq!(consumer.pull(&mut output), 4);
        assert_eq!(&output[0..2], &[2.0, -2.0]);
        assert_eq!(&output[2..4], &[3.0, -3.0]);
        assert_eq!(&output[4..6], &[4.0, -4.0]);
        assert_eq!(&output[6..8], &[5.0, -5.0]);
        assert_eq!(ring.dropped_frames(), 2);
        assert_eq!(ring.overruns(), 1);
        assert_eq!(consumer.dropped_frames(), 2);
        assert_eq!(consumer.overruns(), 1);
    }

    #[test]
    fn ring_clamps_oversized_push_to_newest_frames() {
        let ring = AudioRing::new(4);
        let mut producer = ring.producer();
        let mut consumer = ring.consumer();

        let input = [
            0.0, 0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0, 5.0, -5.0, 6.0, -6.0,
        ];
        assert_eq!(producer.push(&input), 7);

        let mut output = [0.0; 8];
        assert_eq!(consumer.pull(&mut output), 4);
        assert_eq!(output[0], 3.0);
        assert_eq!(output[2], 4.0);
        assert_eq!(output[4], 5.0);
        assert_eq!(output[6], 6.0);
        assert_eq!(ring.dropped_frames(), 3);
        assert_eq!(ring.overruns(), 1);
    }

    #[test]
    fn ring_survives_a_brief_producer_burst() {
        let ring = AudioRing::new(8);
        let mut producer = ring.producer();
        let mut consumer = ring.consumer();

        // Steady exchange.
        for value in 0..10_u32 {
            let frame = stereo_frame(value as f32);
            let doubled = [frame[0], frame[1], frame[0], frame[1]];
            producer.push(&doubled);
            let mut output = [0.0; 4];
            assert_eq!(consumer.pull(&mut output), 2);
            assert_eq!(output, doubled);
        }

        // Producer briefly outruns the consumer by 20 frames.
        let burst: Vec<f32> = (0..30)
            .flat_map(|value| stereo_frame(value as f32))
            .collect();
        assert_eq!(producer.push(&burst), 30);

        let mut output = [0.0; 16];
        assert_eq!(consumer.pull(&mut output), 8);
        assert_eq!(output[0], 22.0);
        assert_eq!(output[14], 29.0);
        assert_eq!(ring.dropped_frames(), 22);
        assert_eq!(ring.overruns(), 1);

        // Subsequent steady frames flow normally.
        let next = [42.0, -42.0];
        producer.push(&next);
        let mut after = [0.0; 2];
        assert_eq!(consumer.pull(&mut after), 1);
        assert_eq!(after, next);
    }

    #[test]
    fn channel_preserves_order_and_reports_full() {
        let (mut sender, mut receiver) = bounded_channel::<u32>(4);
        assert_eq!(sender.capacity(), 4);
        assert!(receiver.try_recv().is_none());

        for value in 0..4 {
            assert!(sender.try_send(value));
        }
        assert!(!sender.try_send(99));
        assert_eq!(sender.len(), 4);

        for expected in 0..4 {
            assert_eq!(receiver.try_recv(), Some(expected));
        }
        assert!(receiver.try_recv().is_none());
        assert!(sender.is_empty());
    }

    #[test]
    fn channel_wraps_around_many_times() {
        let (mut sender, mut receiver) = bounded_channel::<u32>(4);
        for value in 0..1000_u32 {
            assert!(sender.try_send(value));
            assert_eq!(receiver.try_recv(), Some(value));
        }
    }

    #[test]
    fn channel_rounds_capacity_to_a_power_of_two() {
        let (sender, receiver) = bounded_channel::<u32>(3);
        assert_eq!(sender.capacity(), 4);
        assert_eq!(receiver.capacity(), 4);
    }
}
