//! Application list with per-application volume and mute controls.

use gpui::prelude::*;
use gpui::{App, Div, Entity, KeyDownEvent, SharedString, div, img};

use crate::applications::ApplicationRow;
use crate::controller::DeviceController;
use crate::theme::{Radius, RadiusExt, Theme, layout, size, space, text};
use crate::ui::{self, ButtonVariant, FocusBank, MessageKind, StatusTone};

pub fn panel(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let rows = state.application_rows();
    let total = state.applications().len();

    let mut content = div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::XL)
        .child(toolbar(
            controller,
            state,
            theme,
            focus,
            cx,
            total,
            rows.len(),
        ));

    if let Some(error) = state.last_error() {
        content = content.child(error_banner(controller, error, theme, focus, cx));
    }

    if state.is_loading_sessions() && rows.is_empty() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Loading,
            "Scanning audio sessions",
            "Waiting for Windows to report which applications are producing audio.",
        ));
    } else if rows.is_empty() {
        content = content.child(empty_state(controller, state, theme, focus, cx, total));
    } else {
        let mut list = div()
            .flex()
            .flex_col()
            .min_w(space::ZERO)
            .gap(space::MD)
            .child(
                ui::section_header("Applications")
                    .description(
                        "Each card controls every audio session the application currently owns.",
                    )
                    .render(&theme),
            );

        for row in &rows {
            list = list.child(application_row(theme, row, state, controller, focus, cx));
        }

        content = content.child(list);
    }

    content
}

fn toolbar(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
    total: usize,
    visible: usize,
) -> Div {
    let colors = theme.colors;
    let query = state.search_query();
    let searching = !query.is_empty();

    let search_handle = focus.handle("application-search", cx);
    let click_handle = search_handle.clone();
    let search = ui::input("application-search", query.to_owned())
        .width(layout::SEARCH_WIDTH)
        .placeholder("Search applications")
        .start_aligned(true)
        .focus(search_handle)
        .render(&theme)
        .on_click(move |_, window, _| window.focus(&click_handle))
        .on_key_down(search_key_handler(controller.clone()));

    let mut actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .min_w(space::ZERO)
        .gap(space::SM);
    if searching {
        actions = actions.child(
            ui::button(
                "clear-application-search",
                "Clear search",
                ButtonVariant::Ghost,
            )
            .size(ui::ButtonSize::Sm)
            .focus(focus.handle("clear-application-search", cx))
            .on_press({
                let controller = controller.clone();
                move |_, cx| {
                    controller.update(cx, |controller, cx| controller.clear_search(cx));
                }
            })
            .render(&theme),
        );
    }

    let refresh = ui::button("refresh-sessions", "Refresh", ButtonVariant::Outline)
        .size(ui::ButtonSize::Md)
        .loading(state.is_loading_sessions())
        .focus(focus.handle("refresh-sessions", cx))
        .on_press({
            let controller = controller.clone();
            move |window, cx| {
                controller.update(cx, |controller, cx| controller.refresh_sessions(cx));
                // The button is disabled while loading, so it cannot keep
                // focus. Move to the next tab stop immediately.
                window.focus_next();
            }
        });
    actions = actions.child(refresh.render(&theme));

    ui::toolbar()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .min_w(space::ZERO)
                .gap(space::SM)
                .child(search)
                .child(
                    div()
                        .text_size(text::XS)
                        .text_color(colors.muted_foreground)
                        .child(SharedString::from(count_label(total, visible, searching))),
                ),
        )
        .child(actions)
}

fn count_label(total: usize, visible: usize, searching: bool) -> String {
    if searching {
        format!("{visible} of {total}")
    } else {
        format!("{total} application{}", if total == 1 { "" } else { "s" })
    }
}

fn empty_state(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
    total: usize,
) -> Div {
    if total > 0 {
        let clear = ui::button(
            "clear-application-search-empty",
            "Clear search",
            ButtonVariant::Outline,
        )
        .size(ui::ButtonSize::Sm)
        .focus(focus.handle("clear-application-search-empty", cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| controller.update(cx, |controller, cx| controller.clear_search(cx))
        });

        return ui::message(
            &theme,
            MessageKind::Empty,
            "No matching applications",
            format!(
                "No application name contains “{}”. Clear the search to see every application.",
                state.search_query()
            ),
        )
        .child(div().flex().justify_end().child(clear.render(&theme)));
    }

    let refresh = ui::button("refresh-sessions-empty", "Refresh", ButtonVariant::Outline)
        .size(ui::ButtonSize::Sm)
        .focus(focus.handle("refresh-sessions-empty", cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| controller.update(cx, |controller, cx| controller.refresh_sessions(cx))
        });

    ui::message(
        &theme,
        MessageKind::Empty,
        "No applications are playing audio",
        "Start playback in an application and its session will appear here. Windows only reports sessions while they exist.",
    )
    .child(div().flex().justify_end().child(refresh.render(&theme)))
}

fn error_banner(
    controller: &Entity<DeviceController>,
    error: &str,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    // Retry is a normal recovery action, not a destructive one.
    let retry = ui::button(
        "retry-application-platform",
        "Retry",
        ButtonVariant::Outline,
    )
    .size(ui::ButtonSize::Sm)
    .focus(focus.handle("retry-application-platform", cx))
    .on_press({
        let controller = controller.clone();
        move |_, cx| controller.update(cx, |controller, cx| controller.restart(cx))
    });

    ui::message(
        &theme,
        MessageKind::Error,
        "Platform error",
        error.to_owned(),
    )
    .child(div().flex().justify_end().child(retry.render(&theme)))
}

fn application_row(
    theme: Theme,
    row: &ApplicationRow<'_>,
    state: &DeviceController,
    controller: &Entity<DeviceController>,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let colors = theme.colors;
    let application = row.application;
    let id = application.id;
    let levels = row.levels;
    let name = application.identity.display_name();

    let icon = match state.icon(application.icon_key.as_deref()) {
        Some(image) => div()
            .flex_none()
            .size(size::APP_ICON)
            .radius(Radius::Sm)
            .overflow_hidden()
            .child(img(image).size(size::APP_ICON))
            .into_any_element(),
        None => div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(size::APP_ICON)
            .radius(Radius::Sm)
            .bg(colors.muted)
            .text_size(text::XS)
            .text_color(colors.muted_foreground)
            .child(SharedString::from(initial(name)))
            .into_any_element(),
    };

    let mut badges = Vec::new();
    if levels.muted {
        badges.push(ui::badge(&theme, "Muted", StatusTone::Danger).into_any_element());
    } else if levels.mixed_mute {
        badges.push(ui::badge(&theme, "Mixed mute", StatusTone::Neutral).into_any_element());
    }
    if levels.mixed_volume {
        badges.push(ui::badge(&theme, "Mixed volume", StatusTone::Neutral).into_any_element());
    }
    let (state_label, state_tone) = session_state_label(row);
    badges.push(ui::badge(&theme, state_label, state_tone).into_any_element());

    let header = div()
        .flex()
        .flex_wrap()
        .items_center()
        .min_w(space::ZERO)
        .gap(space::SM)
        .child(icon)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(space::ZERO)
                .gap(space::XS)
                .child(
                    div()
                        .truncate()
                        .text_size(text::BASE)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors.foreground)
                        .child(SharedString::from(name.to_owned())),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(text::XS)
                        .text_color(colors.muted_foreground)
                        .child(SharedString::from(row_meta(row))),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .flex_none()
                .flex_wrap()
                .min_w(space::ZERO)
                .gap(space::XS)
                .children(badges),
        );

    let mute = ui::button(
        format!("mute-application-{id}"),
        if levels.muted { "Unmute" } else { "Mute" },
        ButtonVariant::Outline,
    )
    .size(ui::ButtonSize::Sm)
    .focus(focus.handle(format!("mute-application-{id}"), cx))
    .on_press({
        let controller = controller.clone();
        move |_, cx| {
            controller.update(cx, |controller, cx| {
                controller.toggle_application_mute(id, cx);
            });
        }
    });

    let slider = ui::slider(format!("volume-application-{id}"), levels.volume.value())
        .focus(focus.handle(format!("volume-application-{id}"), cx))
        .on_change({
            let controller = controller.clone();
            move |value, _, cx| {
                controller.update(cx, |controller, cx| {
                    controller.set_application_volume(id, value, cx);
                });
            }
        })
        .render(&theme);

    let percent = (levels.volume.value() * 100.0).round() as i32;
    let value = div()
        .flex_none()
        .w(layout::NUMERIC_WIDTH)
        .text_center()
        .text_size(text::BASE)
        .text_color(colors.foreground)
        .child(SharedString::from(format!("{percent}%")));

    let controls = div()
        .flex()
        .flex_wrap()
        .items_center()
        .min_w(space::ZERO)
        .gap(space::SM)
        .child(mute.render(&theme))
        .child(div().flex_1().min_w(layout::SLIDER_MIN_WIDTH).child(slider))
        .child(value);

    ui::card()
        .content(
            div()
                .flex()
                .flex_col()
                .gap(space::LG)
                .child(header)
                .child(controls),
        )
        .render(&theme)
}

fn row_meta(row: &ApplicationRow<'_>) -> String {
    let sessions = row.session_count;
    format!(
        "{} · {} session{}",
        row.endpoint_label(),
        sessions,
        if sessions == 1 { "" } else { "s" }
    )
}

fn session_state_label(row: &ApplicationRow<'_>) -> (&'static str, StatusTone) {
    if row.active_sessions == 0 {
        ("Idle", StatusTone::Neutral)
    } else if row.active_sessions < row.session_count {
        ("Partially active", StatusTone::Warning)
    } else {
        ("Active", StatusTone::Success)
    }
}

fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|character| character.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_owned())
}

fn search_key_handler(
    controller: Entity<DeviceController>,
) -> impl Fn(&KeyDownEvent, &mut gpui::Window, &mut App) + 'static {
    move |event, _window, cx| {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control
            || keystroke.modifiers.alt
            || keystroke.modifiers.platform
            || keystroke.modifiers.function
        {
            return;
        }

        match keystroke.key.as_str() {
            "backspace" => {
                controller.update(cx, |controller, cx| controller.backspace_search(cx));
                cx.stop_propagation();
            }
            "escape" => {
                controller.update(cx, |controller, cx| controller.clear_search(cx));
                cx.stop_propagation();
            }
            // Enter and Tab keep their normal meaning; the search applies
            // while typing, so there is nothing to submit.
            "enter" | "tab" => {}
            key => {
                let typed = keystroke
                    .key_char
                    .as_deref()
                    .filter(|text| text.chars().count() == 1)
                    .or_else(|| (key.chars().count() == 1).then_some(key));

                if let Some(text) = typed
                    && let Some(character) = text.chars().next()
                    && !character.is_control()
                {
                    controller.update(cx, |controller, cx| {
                        controller.push_search_char(character, cx);
                    });
                    cx.stop_propagation();
                }
            }
        }
    }
}
