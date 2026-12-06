//! Assembles the window from `space-ui` components: maps app state to component props and
//! wires component callbacks back to [`SpaceApp`] methods. No styling lives here.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use space_core::{Approval, PluginSource, PluginStatus, grants};

use crate::images::GpuiFormat as _;
use gpui::component::input::InputState;
use space_core::protocol::service::{SettingKind, round_days};
use space_ui::components::model_picker::PickerPane;
use space_ui::components::composer::{
    Composer, ComposerBlocker, ComposerControls, ComposerHandlers, ComposerMenu, FolderPage, Handler, ModeChoice,
};
use space_ui::components::settings::{
    Catalog, FieldControl, FieldView, ModelChoice, PluginApproval, PluginRow, SettingsHandlers, SettingsPage, TextField,
};
use space_ui::components::follow_scroll::FollowListArea;
use space_ui::components::right_pane::PaneView;
use space_ui::components::images::{Pic, ViewerHandlers, viewer};
use space_ui::components::message_actions::ActionHandlers;
use space_ui::components::trajectory::{TrajectoryHandlers, TrajectoryView};
use space_ui::components::shell::{
    banner, confirm_card, empty_heading, panel, problem_card, side_panel, sidebar_foot,
};
use space_ui::components::thread_row::{ProjectHeader, RowIndicator, ThreadRow, done_header, section_header};

use crate::pin::SidebarRow;
use space_ui::components::title_bar::{TitleBar, TitleBarNav};
use gpui::component::Icon;
use gpui::assets::IconName as Lucide;
use space_ui::components::find::find_bar;
use space_ui::components::transcript::{FindMarks, RewindMarks, TranscriptView, UserExtras, transcript_block, transcript_blocks};
use space_ui::format::{self, Preview};
use space_ui::theme::{color, size, text};
use space_ui::ClickHandler;

use crate::app::{
    CloseSettings, ClosePaneTab, CloseThread, DeleteThread, InstallCli, MarkDone, CyclePermissionMode, NextThread, PreviousThread, FocusComposer, GoBack, GoForward, MaximizePane, NewPaneTab, NewThread,
    NextPaneTab, OpenSettings, PreviousPaneTab, Quit, ScrollToBottom, SpaceApp, ToggleSidebar, ToggleRightPane, ShowTerminal, ShowFiles, ShowSideChat, ShowChanges, ToggleTrajectory,
    OpenFind, FindNext, FindPrevious, CloseFind, ToggleSearch, ToggleDoneView, CloseSearch, SearchUp, SearchDown, RenameThread, TogglePinThread, UndoRewind,
};
use crate::settings::SaveKind;
use crate::threads::Thread;

/// A click callback that runs `f` on the app.
pub(crate) fn click(cx: &mut Context<SpaceApp>, f: impl Fn(&mut SpaceApp, &mut Window, &mut Context<SpaceApp>) + 'static) -> ClickHandler {
    Rc::new(cx.listener(move |this, _: &ClickEvent, w, cx| f(this, w, cx)))
}

/// A plain callback that runs `f` on the app.
fn handler(cx: &mut Context<SpaceApp>, f: impl Fn(&mut SpaceApp, &mut Window, &mut Context<SpaceApp>) + 'static) -> Handler {
    let this = cx.entity().downgrade();
    Rc::new(move |w, cx| {
        let _ = this.update(cx, |this, cx| f(this, w, cx));
    })
}

pub fn render_root(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>) -> impl IntoElement {
    #[cfg(feature = "dev")]
    crate::bench::count_root_render();
    // A stopped turn's queued messages go back into the composer; so does a message rewound to.
    app.restore_stopped_queue(window, cx);
    app.apply_composer_changes(window, cx);
    app.sync_composer_placeholder(window, cx);
    let clock = space_ui::clock::AnimationClock::global(cx);
    let (now, pinned, clock_running) = (clock.now(), clock.pinned(), clock.is_running());
    let (shown, moving) = app.sidebar_shown.at(now, pinned);
    if moving && clock_running {
        #[allow(clippy::disallowed_methods, reason = "the sidebar slide: a bounded transition that stops at rest")]
        window.request_animation_frame();
    }
    let nav = TitleBarNav {
        sidebar_open: app.sidebar_open,
        // On the Settings page, Back returns to the current thread.
        can_back: (app.show_settings && app.current().is_some()) || app.back.iter().any(|k| app.thread(*k).is_some()),
        can_forward: app.forward.iter().any(|k| app.thread(*k).is_some()),
        on_toggle_sidebar: click(cx, |this, _, cx| this.toggle_sidebar(cx)),
        on_back: click(cx, |this, w, cx| this.go_back(w, cx)),
        on_forward: click(cx, |this, w, cx| this.go_forward(w, cx)),
        on_new_thread: click(cx, |this, w, cx| this.new_thread(None, w, cx)),
        new_thread_active: !app.show_settings && app.current().is_some_and(Thread::is_empty),
        on_search: click(cx, |this, w, cx| this.toggle_search(w, cx)),
        search_active: app.searching(),
        on_done: click(cx, |this, w, cx| this.toggle_done_view(w, cx)),
        done_active: app.showing_done(),
    };

    // The terminal pane, when the current thread has it open (and a terminal plugin runs).
    let terminal_key = app.selected.filter(|k| {
        !app.show_settings && app.terminals.pane(*k).is_some_and(|p| p.open)
    });
    app.terminals.set_visible(terminal_key.and_then(|k| app.terminals.selected(k)).map(|s| s.id.clone()).as_deref());
    let terminal_open = terminal_key.is_some();
    app.terminal_slide(cx);
    app.maximize_slide(window, cx);
    let (terminal_shown, terminal_moving) = app.terminal_shown.at(now, pinned);
    let (_, maximize_moving) = app.pane_max.at(now, pinned);
    if (terminal_moving || maximize_moving) && clock_running {
        #[allow(clippy::disallowed_methods, reason = "the terminal and pane slides: bounded transitions that stop at rest")]
        window.request_animation_frame();
    }
    // Drawn while open, and while it slides away after hiding.
    let terminal_drawn = terminal_key.or_else(|| {
        app.selected.filter(|k| {
            terminal_shown > 0. && !app.show_settings && app.terminals.pane(*k).is_some()
        })
    });
    let title = if app.show_settings {
        format!("Settings · {}", app.current_settings_tab().label())
    } else {
        app.current().map(|t| t.title()).unwrap_or_default()
    };
    // Entering and leaving fullscreen resize the window, which renders it again.
    let title_bar = TitleBar::new(title, nav, shown)
    .fullscreen(window.is_fullscreen())
    .when_some((!app.show_settings).then(|| app.share_view(cx)).flatten(), |b, s| b.share(s))
    .when_some((!app.show_settings).then(|| app.open_in_view(cx)).flatten(), |b, o| b.open_in(o))
    // The trajectory's button: with a trajectory plugin, on a thread that has started.
    .when(!app.show_settings && app.host.has_trajectory() && app.current().is_some_and(|t| !t.is_empty()), |b| {
        b.trajectory(app.trajectory_shown(), click(cx, |this, w, cx| this.toggle_trajectory(w, cx)))
    })
    .when(!app.show_settings && app.current().is_some(), |b| {
        b.right_pane(terminal_open, click(cx, |this, w, cx| this.toggle_right_pane(w, cx)))
    });
    let content = if app.show_settings {
        panel().flex_1().min_w_0().flex().flex_col().child(settings(app, window, cx)).into_any_element()
    } else {
        let body = body(app);
        // A sidebar or pane opened by hand that leaves the chat too narrow: say so over it.
        let body = if app.chat_too_narrow(window) {
            div().relative().flex_1().min_h_0().flex().flex_col().child(body).child(app.too_narrow_overlay(cx)).into_any_element()
        } else {
            body
        };
        match terminal_drawn {
            Some(key) => with_terminal(app, key, body, terminal_shown, window, cx),
            None => panel().flex_1().min_w_0().flex().flex_col().child(body).into_any_element(),
        }
    };
    // Under the title bar, on the window's chrome with a small gap around each: the sidebar's
    // panel, then the content's panels. The sidebar's view holds still, anchored to the window's
    // left: opening or closing it, the content's edge slides off it or back over it. Its panel
    // is what widens, with the gap after it, so the moving edge keeps its rounded corners and
    // hairline (as the right pane's does), and hidden, neither takes any room.
    let sidebar_slot = (shown > 0.).then(|| {
        let view = div().absolute().top_0().left_0().h_full().w(size::SIDEBAR_W - px(2.)).child(crate::regions::cached(&app.regions().sidebar));
        div().flex_none().h_full().w((size::SIDEBAR_W + size::PANEL_GAP) * shown).pr(size::PANEL_GAP).child(side_panel().relative().size_full().child(view))
    });
    let inset = size::PANEL_INSET;
    let below = div()
        .flex_1()
        .min_h_0()
        .flex()
        .px(inset)
        .pb(inset)
        .children(sidebar_slot)
        .child(div().flex_1().min_w_0().h_full().flex().child(content));

    div()
        .id("space-root")
        .key_context("Space")
        // A press, release or scroll may start, finish, clear or move a selection to quote.
        .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, w, cx| this.refresh_quote_offer(w, cx)))
        .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, w, cx| this.refresh_quote_offer(w, cx)))
        .on_scroll(cx.listener(|this, _: &ScrollEvent, w, cx| {
            if this.quote_offer.is_some() {
                this.refresh_quote_offer(w, cx);
                cx.notify();
            }
        }))
        // Focus sink: a click on anything non-focusable lands here and blurs the composer.
        .track_focus(&app.focus)
        .when(app.takes_dropped_files(), |d| crate::attach::file_drop_target(d, cx))
        .on_action(cx.listener(|this, _: &NewThread, window, cx| this.new_thread(None, window, cx)))
        .on_action(cx.listener(|this, _: &InstallCli, window, cx| this.install_cli(window, cx)))
        .on_action(cx.listener(|this, _: &CloseThread, window, cx| this.close_current_thread(window, cx)))
        .on_action(cx.listener(|this, _: &MarkDone, window, cx| {
            if !this.marks_done_or_reopen(window, cx) {
                this.mark_current_done(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &DeleteThread, window, cx| {
            if !this.marks_delete(window, cx) {
                this.delete_current_done(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &RenameThread, window, cx| this.rename_current_thread(window, cx)))
        .on_action(cx.listener(|this, _: &TogglePinThread, _, cx| {
            if !this.marks_pin(cx) {
                this.toggle_pin_current(cx);
            }
        }))
        .on_action(cx.listener(|this, _: &space_ui::actions::OpenInLastApp, _, cx| this.open_thread_folder(None, cx)))
        .on_action(cx.listener(|this, _: &NextThread, window, cx| this.step_thread(1, window, cx)))
        .on_action(cx.listener(|this, _: &PreviousThread, window, cx| this.step_thread(-1, window, cx)))
        .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
        .on_action(cx.listener(|this, _: &ToggleTrajectory, window, cx| this.toggle_trajectory(window, cx)))
        .on_action(cx.listener(|this, _: &GoBack, window, cx| this.go_back(window, cx)))
        .on_action(cx.listener(|this, _: &GoForward, window, cx| this.go_forward(window, cx)))
        .on_action(cx.listener(|this, _: &FocusComposer, window, cx| this.focus_composer(window, cx)))
        .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.toggle_settings(window, cx)))
        .on_action(cx.listener(|this, _: &ScrollToBottom, _, cx| this.scroll_to_bottom(cx)))
        .on_action(cx.listener(|this, _: &CyclePermissionMode, _, cx| this.cycle_mode(cx)))
        .on_action(cx.listener(|this, _: &ToggleRightPane, window, cx| this.toggle_right_pane(window, cx)))
        .on_action(cx.listener(|this, _: &ShowTerminal, window, cx| this.show_pane_view(PaneView::Terminal, window, cx)))
        .on_action(cx.listener(|this, _: &ShowFiles, window, cx| this.show_pane_view(PaneView::Files, window, cx)))
        .on_action(cx.listener(|this, _: &ShowSideChat, window, cx| this.show_pane_view(PaneView::SideChat, window, cx)))
        .on_action(cx.listener(|this, _: &ShowChanges, window, cx| this.show_pane_view(PaneView::Changes, window, cx)))
        .on_action(cx.listener(|this, _: &NewPaneTab, window, cx| this.new_pane_tab(window, cx)))
        .on_action(cx.listener(|this, _: &ClosePaneTab, window, cx| this.close_pane_item(window, cx)))
        .on_action(cx.listener(|this, _: &NextPaneTab, window, cx| this.step_pane_tab(1, window, cx)))
        .on_action(cx.listener(|this, _: &PreviousPaneTab, window, cx| this.step_pane_tab(-1, window, cx)))
        .on_action(cx.listener(|this, _: &MaximizePane, _, cx| this.toggle_pane_maximized(cx)))
        .on_action(cx.listener(|this, _: &Quit, window, cx| this.quit(window, cx)))
        .on_action(cx.listener(|this, _: &OpenFind, window, cx| this.open_find(window, cx)))
        .on_action(cx.listener(|this, _: &FindNext, window, cx| this.find_step(true, window, cx)))
        .on_action(cx.listener(|this, _: &FindPrevious, window, cx| this.find_step(false, window, cx)))
        .on_action(cx.listener(|this, _: &CloseFind, window, cx| this.close_find(true, window, cx)))
        .on_action(cx.listener(|this, _: &ToggleSearch, window, cx| this.toggle_search(window, cx)))
        .on_action(cx.listener(|this, _: &ToggleDoneView, window, cx| this.toggle_done_view(window, cx)))
        .on_action(cx.listener(|this, _: &CloseSearch, window, cx| this.escape_search(window, cx)))
        .on_action(cx.listener(|this, _: &SearchUp, _, cx| this.move_search_cursor(-1, cx)))
        .on_action(cx.listener(|this, _: &SearchDown, _, cx| this.move_search_cursor(1, cx)))
        // ⌘ held turns the composer's queue button white (after this step), and alone numbers
        // the sidebar rows (shown after a moment); letting go goes to the row whose number was
        // typed (see `jump`).
        .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, window, cx| {
            let m = &e.modifiers;
            let alone = m.platform && !m.alt && !m.control && !m.shift;
            if this.cmd_held != m.platform || this.cmd_alone != alone {
                let released = this.cmd_held && !m.platform;
                if !this.cmd_held && m.platform {
                    this.cmd_digits.clear();
                    this.cmd_other = false;
                }
                this.cmd_held = m.platform;
                if this.cmd_alone != alone {
                    this.cmd_alone = alone;
                    this.cmd_alone_changed(alone, cx);
                }
                if released {
                    this.cmd_released(window, cx);
                }
                cx.notify();
            }
        }))
        // A digit with ⌘ held picks a sidebar row; it goes no further.
        .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
            if e.keystroke.modifiers.platform && this.cmd_key(&e.keystroke, cx) {
                cx.stop_propagation();
            }
        }))
        // Two-finger swipes show and hide a pane (Settings ▸ Trackpad): seen before anything
        // scrolls (capture phase, wherever the pointer is), so a swipe's scrolling is taken. Content
        // that scrolls sideways marks itself as it paints (`side_scroll::mark`), after this.
        .child({
            let this = cx.entity().downgrade();
            canvas(
                |_, window, cx| space_ui::side_scroll::new_frame(window, cx),
                move |_, _, window, _| {
                    window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = this.update(cx, |this, cx| this.scrolled(e, window, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        })
        // Esc in the composer leaves rewind mode, closes the `/` menu, stops the agent while
        // it works, clears a selection of threads, leaves the Done view, and twice in a moment with nothing in it picks a message to go back to
        // (open panels and menus close first). In a message being edited, it leaves it as it was.
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
            if e.keystroke.key != "escape" || e.keystroke.modifiers.modified() || this.usage_open.is_some() {
                return;
            }
            if this.rewind.editor.as_ref().is_some_and(|ed| ed.input.read(cx).focus_handle(cx).is_focused(window)) {
                this.cancel_edit(window, cx);
                cx.stop_propagation();
                return;
            }
            if !this.input.read(cx).focus_handle(cx).is_focused(window) {
                return;
            }
            if this.rewind.mode.is_some() {
                this.leave_rewind_mode(cx);
                cx.stop_propagation();
            } else if this.close_command_menu(cx) {
                cx.stop_propagation();
            } else if this.current().is_some_and(|t| t.state.running) {
                this.cancel(cx);
                cx.stop_propagation();
            } else if !this.marks.ids.is_empty() {
                this.clear_marks(cx);
                cx.stop_propagation();
            } else if this.showing_done() {
                this.close_done_view(cx);
                cx.stop_propagation();
            } else if this.esc_for_rewind(cx) {
                cx.stop_propagation();
            }
        }))
        // ⌘Z undoes the last rewind or Done: from the composer while it holds nothing of yours
        // since, and anywhere no text field has focus.
        .capture_action(cx.listener(|this, _: &gpui::component::input::Undo, window, cx| {
            if this.input.read(cx).focus_handle(cx).is_focused(window) && this.undo_key(true, window, cx) {
                cx.stop_propagation();
            }
        }))
        // ⌘⌫ in the composer deletes the done thread being read while nothing is typed (with
        // text, it deletes to the line's start, as in any text field).
        .capture_action(cx.listener(|this, _: &gpui::component::input::DeleteToBeginningOfLine, window, cx| {
            if this.input.read(cx).focus_handle(cx).is_focused(window) && this.input.read(cx).value().is_empty() && this.reading_done().is_some() {
                cx.stop_propagation();
                this.delete_current_done(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &UndoRewind, window, cx| {
            this.undo_key(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &gpui::component::input::Undo, window, cx| {
            this.undo_key(false, window, cx);
        }))
        // Dragging the pane's divider: window-level listeners, so the drag follows the pointer
        // wherever it goes (over the pane, the chat's too-narrow overlay, or out of the window).
        .when(app.terminals.drag.is_some(), |d| {
            let this = cx.entity().downgrade();
            d.cursor_col_resize().child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let moved = this.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                            if phase != DispatchPhase::Bubble {
                                return;
                            }
                            let _ = moved.update(cx, |this, cx| {
                                let room = this.pane_room(window);
                                this.terminals.drag_to(f32::from(e.position.x), room);
                                cx.notify();
                            });
                        });
                        let released = this.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
                                return;
                            }
                            let _ = released.update(cx, |this, cx| {
                                this.terminals.drag = None;
                                let width = this.terminals.width;
                                this.settings.update(|s| s.pane_width = Some(width));
                                cx.notify();
                            });
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
        })
        // Esc closes a message's usage panel, the context panel or a composer menu (the model
        // picker steps back from one of its lists first).
        .when(app.usage_open.is_some(), |d| {
            d.on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    let back = this.usage_open.as_deref().and_then(composer_menu).and_then(|m| m.back());
                    this.show_usage(back.map(menu_slot), cx);
                    this.left_branch_page(w, cx);
                }
            }))
        })
        // Only while the page (or the Done view) is open, so Esc is free otherwise.
        .when(app.show_settings, |d| {
            d.on_action(cx.listener(|this, _: &CloseSettings, window, cx| this.close_settings(window, cx)))
        })
        .when(app.showing_done(), |d| d.on_action(cx.listener(|this, _: &CloseSettings, _, cx| this.close_done_view(cx))))
        .size_full()
        .flex()
        .flex_col()
        .bg(color::bg_sidebar())
        .text_color(color::text())
        .font_family(text::UI_FONT)
        .text_size(text::MD)
        .relative()
        .child(title_bar)
        .child(below)
        .child(space_ui::components::tip::layer(window, cx))
        .children(app.quote_button(window, cx))
        .children(notice(app, cx))
        .children(app.paste_view.as_ref().map(|(body, chars)| {
            space_ui::components::pastes::text_view(body.clone(), *chars, &app.viewer_focus, handler(cx, |this, w, cx| this.close_paste_view(w, cx)))
        }))
        .children(app.viewer.as_ref().map(|(pics, ix)| {
            viewer(pics, *ix, &app.viewer_focus, ViewerHandlers {
                on_close: handler(cx, |this, w, cx| this.close_viewer(w, cx)),
                on_step: {
                    let this = cx.entity().downgrade();
                    Rc::new(move |by, _: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| this.step_viewer(by, cx));
                    })
                },
            })
        }))
}

/// The notice in the window's bottom-right corner (over the composer too), if one is up.
fn notice(app: &SpaceApp, cx: &mut Context<SpaceApp>) -> Option<AnyElement> {
    use space_ui::components::notice::{self, MARGIN, Notice};
    let Some(n) = app.rewind.notice.as_ref() else { return crate::update::element(app, cx) };
    let icon = match n.kind {
        crate::rewind::NoticeKind::Rewound => Icon::new(Lucide::RotateCcw),
        crate::rewind::NoticeKind::Edited => Icon::new(Lucide::Pencil),
        crate::rewind::NoticeKind::Problem => Icon::new(gpui::component::IconName::TriangleAlert),
        crate::rewind::NoticeKind::Done => Icon::new(Lucide::Archive),
        crate::rewind::NoticeKind::Shared | crate::rewind::NoticeKind::ConfirmStopSharing => Icon::new(Lucide::Share2),
    };
    let key = n.key;
    let done = n.kind == crate::rewind::NoticeKind::Done;
    let can_undo = match n.kind {
        crate::rewind::NoticeKind::Problem | crate::rewind::NoticeKind::Shared | crate::rewind::NoticeKind::ConfirmStopSharing => false,
        crate::rewind::NoticeKind::Done => app.rewind.done.is_some(),
        _ => app.thread(key).is_some_and(|t| !t.undo.is_empty()),
    };
    let undo = can_undo.then(|| {
        let this = cx.entity().downgrade();
        let on_undo: notice::Handler = Rc::new(move |w, cx| {
            let _ = this.update(cx, |this, cx| if done { this.undo_done(w, cx) } else { this.undo_rewind(key, cx) });
        });
        (SharedString::from("⌘Z"), on_undo)
    });
    let element = notice::notice(Notice {
        icon,
        title: n.title.clone().into(),
        body: n.body.clone().map(Into::into),
        kept: n.kept.iter().map(|(path, why)| (path.clone().into(), SharedString::from(*why))).collect(),
        error: n.kind == crate::rewind::NoticeKind::Problem,
        undo,
        actions: n
            .actions
            .iter()
            .map(|(label, action)| {
                let action = action.clone();
                let on_click: notice::Handler = {
                    let this = cx.entity().downgrade();
                    Rc::new(move |w, cx| {
                        let _ = this.update(cx, |this, cx| this.notice_action(action.clone(), w, cx));
                    })
                };
                (SharedString::from(label.clone()), on_click)
            })
            .collect(),
        on_close: handler(cx, |this, _, cx| this.close_notice(cx)),
    });
    Some(div().absolute().right(MARGIN).bottom(MARGIN).child(element).into_any_element())
}

/// A queued message's picture (prepared, not saved yet).
fn queued_pic(p: &crate::images::Prepared) -> Pic {
    Pic { src: Arc::new(Image::from_bytes(p.gpui_format(), p.bytes.to_vec())).into(), width: p.width, height: p.height }
}

/// The sidebar's box: Settings' pages while it's open, else the threads; Settings at its foot.
/// Which list the sidebar shows (its rows are spliced within one; switching resets it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SidebarMode {
    Settings,
    Inbox,
    Done,
    Search,
}

/// A row's identity in the sidebar's list: what it shows, not where (`SpaceApp::sync_sidebar_list`).
fn row_id(row: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher as _;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    row.hash(&mut h);
    h.finish()
}

/// The sidebar's rows as a list (docs/performance.md, Lists): only the rows on screen are built
/// (`build`, by index), then what's `after` them (a hint when there are none) and the foot.
fn sidebar_list(
    app: &SpaceApp,
    mode: SidebarMode,
    ids: Vec<u64>,
    build: impl Fn(&SpaceApp, usize, &mut Window, &mut Context<SpaceApp>) -> Option<AnyElement> + 'static,
    after: Option<AnyElement>,
    foot: Div,
    cx: &mut Context<SpaceApp>,
) -> AnyElement {
    let n = ids.len();
    app.sync_sidebar_list(mode, ids);
    let this = cx.entity().downgrade();
    let rows = list(app.sidebar_list.clone(), move |ix, window, cx| {
        let row = this.update(cx, |app, cx| build(app, ix, window, cx)).ok().flatten().unwrap_or_else(|| div().into_any_element());
        // Spaced and padded as the column of rows was.
        div().px_1p5().pb_0p5().when(ix == 0, |d| d.pt_1()).when(ix + 1 == n, |d| d.pb_4()).child(row).into_any_element()
    })
    .flex_1()
    .min_h_0();
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(rows)
        .children(after.map(|a| div().px_1p5().child(a)))
        .child(foot)
        .into_any_element()
}

fn sidebar(app: &SpaceApp, window: &Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    let foot = sidebar_foot(app.show_settings, click(cx, |this, w, cx| this.toggle_settings(w, cx)));
    if app.show_settings {
        let tabs = Rc::new(app.settings_tabs());
        let ids = tabs.iter().map(|t| row_id(&t.label())).collect();
        let build = move |app: &SpaceApp, ix: usize, _: &mut Window, cx: &mut Context<SpaceApp>| {
            let tab = *tabs.get(ix)?;
            Some(
                ThreadRow::new(("settings-tab", ix), tab.label())
                    .selected(tab == app.current_settings_tab())
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_settings_tab(tab, cx)))
                    .into_any_element(),
            )
        };
        return sidebar_list(app, SidebarMode::Settings, ids, build, None, foot, cx);
    }
    if app.searching() {
        return search_sidebar(app, foot, window, cx);
    }
    if app.showing_done() {
        return done_sidebar(app, foot, cx);
    }
    // Pinned threads first, under "Pinned", then every thread under its project's header
    // (`sidebar_rows`); a new thread isn't listed until its first message is sent (the new-thread
    // button shows it's the current one). Headers are rows of their own; ⌘-numbers count only
    // the threads'.
    let listed = Rc::new(app.sidebar_rows());
    let shortcuts = Rc::new(app.row_shortcuts_for(listed.iter().map(|r| matches!(r, SidebarRow::Thread { .. })).collect()));
    let ids = listed.iter().map(row_id).collect();
    let build = move |app: &SpaceApp, ix: usize, _: &mut Window, cx: &mut Context<SpaceApp>| inbox_row(app, listed.get(ix)?, ix, shortcuts.get(ix).cloned().flatten(), cx);
    sidebar_list(app, SidebarMode::Inbox, ids, build, None, foot, cx)
}

/// A thread row's indicator. On the Settings page no thread is shown, so none is selected.
fn row_indicator(app: &SpaceApp, t: &Thread) -> RowIndicator {
    let selected = app.selected == Some(t.key) && !app.show_settings;
    let failed = matches!(format::thread_preview(&t.state), Preview::Error(_)) || t.error.is_some();
    // Paused: a tool call waits for the guardrail, or the model request for the network.
    RowIndicator::resolve_paused(
        t.state.held().is_some() || (t.state.running && t.state.retry.is_some()),
        selected,
        t.state.running || (t.queued.is_some() && t.error.is_none()),
        t.state.pending_permission().is_some(),
        t.unread > 0,
        failed,
    )
}

/// Row `ix` of the inbox.
fn inbox_row(app: &SpaceApp, row: &SidebarRow, ix: usize, shortcut: Option<(SharedString, bool)>, cx: &mut Context<SpaceApp>) -> Option<AnyElement> {
    match row {
        SidebarRow::PinnedHeader => Some(section_header("Pinned", ix == 0).into_any_element()),
        SidebarRow::Project(p) => {
            let indicator = RowIndicator::most_urgent(p.keys.iter().filter_map(|k| app.thread(*k)).map(|t| row_indicator(app, t)));
            let (toggle, new, pin) = (p.root.clone(), p.root.clone(), p.root.clone());
            Some(
                ProjectHeader::new(p.root.to_string_lossy().into_owned(), p.name.clone())
                    .parent(p.parent.clone())
                    .collapsed(p.collapsed, p.keys.len(), indicator)
                    .pinned(p.pinned)
                    .first(ix == 0)
                    .on_toggle(cx.listener(move |this, _, _, cx| this.toggle_project(&toggle, false, cx)))
                    .on_pin(cx.listener(move |this, _, _, cx| this.toggle_pin_project(&pin, cx)))
                    .on_new(cx.listener(move |this, _, w, cx| this.new_thread(Some(new.clone()), w, cx)))
                    .into_any_element(),
            )
        }
        SidebarRow::Thread { key, pinned, in_pinned } => {
            let (key, t) = (*key, app.thread(*key)?);
            let selected = app.selected == Some(key) && !app.show_settings;
            let marked = app.marked(&t.id);
            // Two rows can show one thread (a pinned one), so each has its own id.
            let id = SharedString::from(format!("thread-{key}{}", if *in_pinned { "-pinned" } else { "" }));
            let tid = t.id.clone();
            Some(
                ThreadRow::new(id, t.title())
                    .selected(selected || marked)
                    .indicator(row_indicator(app, t))
                    .terminal(!selected && app.terminals.active(key))
                    .pinned(*pinned && !*in_pinned)
                    .shortcut(shortcut)
                    .count(app.menu_count(&t.id, false))
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        if !this.click_row(&tid, e, cx) {
                            this.select_thread(key, w, cx);
                        }
                    }))
                    .on_pin(app.menu_pinned(key), !t.is_empty(), cx.listener(move |this, _, _, cx| this.row_pin(key, cx)))
                    .on_rename(cx.listener(move |this, _, w, cx| this.rename_thread(key, w, cx)))
                    .on_done(cx.listener(move |this, _, w, cx| this.row_done(key, w, cx)))
                    .into_any_element(),
            )
        }
    }
}

/// The sidebar's Done view (⇧⌘D, or the title bar's Done button): "Done" and how many, then the
/// done threads grouped by project as the inbox is (`done_rows`), the last done first in each.
/// A click opens one to read (its row selected); its restore button reopens it, and the view
/// stays.
fn done_sidebar(app: &SpaceApp, foot: Div, cx: &mut Context<SpaceApp>) -> AnyElement {
    let done = Rc::new(app.done_rows());
    let shortcuts = Rc::new(app.row_shortcuts_for(done.iter().map(|r| matches!(r, space_core::sidebar::Row::Thread { .. })).collect()));
    let count: usize = done.iter().map(|r| if let space_core::sidebar::Row::Project(p) = r { p.keys.len() } else { 0 }).sum();
    let hint = (count == 0).then(|| div().px_2p5().py_2().text_size(text::SM).text_color(color::text_3()).child("No done threads").into_any_element());
    let ids = done.iter().map(row_id).collect();
    let build = move |app: &SpaceApp, ix: usize, _: &mut Window, cx: &mut Context<SpaceApp>| done_row(app, done.get(ix)?, ix, shortcuts.get(ix).cloned().flatten(), cx);
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(done_header(count))
        .child(div().flex_1().min_h_0().child(sidebar_list(app, SidebarMode::Done, ids, build, hint, foot, cx)))
        .into_any_element()
}

/// Row `ix` of the Done view.
fn done_row(app: &SpaceApp, row: &space_core::sidebar::Row<String>, ix: usize, shortcut: Option<(SharedString, bool)>, cx: &mut Context<SpaceApp>) -> Option<AnyElement> {
    match row {
        space_core::sidebar::Row::PinnedHeader => None,
        space_core::sidebar::Row::Project(p) => {
            let (toggle, pin) = (p.root.clone(), p.root.clone());
            Some(
                ProjectHeader::new(format!("done-{}", p.root.display()), p.name.clone())
                    .parent(p.parent.clone())
                    .collapsed(p.collapsed, p.keys.len(), RowIndicator::None)
                    .pinned(p.pinned)
                    .first(ix == 0)
                    .on_toggle(cx.listener(move |this, _, _, cx| this.toggle_project(&toggle, true, cx)))
                    .on_pin(cx.listener(move |this, _, _, cx| this.toggle_pin_project(&pin, cx)))
                    .into_any_element(),
            )
        }
        space_core::sidebar::Row::Thread { key: id, .. } => {
            let meta = app.done_threads.iter().find(|m| &m.id == id)?;
            let reading = app.reading_done();
            let (open, reopen, delete) = (id.clone(), id.clone(), id.clone());
            Some(
                ThreadRow::new(SharedString::from(format!("done-{id}")), meta.title.clone())
                    .done(true)
                    .selected(reading.as_deref() == Some(id.as_str()) || app.marked(id))
                    .shortcut(shortcut)
                    .count(app.menu_count(id, true))
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        if !this.click_row(&open, e, cx) {
                            this.view_done_thread(&open, w, cx);
                        }
                    }))
                    .on_reopen(cx.listener(move |this, _, w, cx| this.row_reopen(&reopen, w, cx)))
                    .on_delete(cx.listener(move |this, _, w, cx| this.row_delete(delete.clone(), w, cx)))
                    .into_any_element(),
            )
        }
    }
}

/// The sidebar while searching threads (`search`): the field and Include Done, then the threads
/// that match, grouped by project, each with the line it matched in.
fn search_sidebar(app: &SpaceApp, foot: Div, window: &Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    let Some(search) = app.search.as_ref() else { return div().into_any_element() };
    let rows = Rc::new(app.search_rows());
    let shortcuts = Rc::new(app.row_shortcuts_for(rows.iter().map(|r| matches!(r, space_core::sidebar::Row::Thread { .. })).collect()));
    let ids: Vec<u64> = rows.iter().map(row_id).collect();
    let empty = ids.is_empty();
    let query = search.input.read(cx).value().to_string();
    let hint = empty.then(|| space_ui::components::thread_search::search_hint(&query, search.busy).into_any_element());
    let include = cx.listener(|this, on: &bool, _, cx| this.set_search_done(*on, cx));
    let header = space_ui::components::thread_search::search_header(
        &search.input,
        app.settings.settings.search_done,
        std::rc::Rc::new(move |on, w, cx| include(&on, w, cx)),
        window,
    );
    let build = move |app: &SpaceApp, ix: usize, _: &mut Window, cx: &mut Context<SpaceApp>| search_row(app, rows.get(ix)?, ix, shortcuts.get(ix).cloned().flatten(), cx);
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(div().flex_1().min_h_0().child(sidebar_list(app, SidebarMode::Search, ids, build, hint, foot, cx)))
        .into_any_element()
}

/// Row `ix` of the search results.
fn search_row(app: &SpaceApp, row: &space_core::sidebar::Row<String>, ix: usize, shortcut: Option<(SharedString, bool)>, cx: &mut Context<SpaceApp>) -> Option<AnyElement> {
    let search = app.search.as_ref()?;
    let shown = app.current().filter(|_| !app.show_settings).map(|t| t.id.clone());
    Some(match row {
        space_core::sidebar::Row::PinnedHeader => div().into_any_element(),
        space_core::sidebar::Row::Project(p) => ProjectHeader::new(format!("search-{}", p.root.display()), p.name.clone())
            .parent(p.parent.clone())
            .pinned(p.pinned)
            .first(ix == 0)
            .into_any_element(),
        space_core::sidebar::Row::Thread { key: id, .. } => {
            let (title, done, snippet) = app.search_result(id).unwrap_or_default();
            let open = id.clone();
            let row = ThreadRow::new(SharedString::from(format!("search-{id}")), title)
                .done(done)
                .snippet(snippet)
                .selected(shown.as_deref() == Some(id.as_str()) || app.marked(id))
                .force_hover(search.cursor.as_deref() == Some(id.as_str()) && shown.as_deref() != Some(id.as_str()))
                .shortcut(shortcut)
                .count(app.menu_count(id, done))
                .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                    if !this.click_row(&open, e, cx) {
                        this.open_search_result(&open, w, cx);
                    }
                }));
            // Mark as Done, or Reopen, as fits the result.
            let inbox_key = app.threads.iter().find(|t| t.id == *id && t.done_ms.is_none()).map(|t| t.key);
            match inbox_key {
                Some(key) => row.on_done(cx.listener(move |this, _, w, cx| this.row_done(key, w, cx))),
                None => {
                    let reopen = id.clone();
                    row.on_reopen(cx.listener(move |this, _, w, cx| this.row_reopen(&reopen, w, cx)))
                }
            }
            .into_any_element()
        }
    })
}

/// The thread's body with the terminal pane beside it (or instead of it, maximized). `shown`:
/// how far the pane has slid in (0..1); its column grows to its width while the pane inside
/// keeps that width, so it slides in from the right without its terminal resizing. While it
/// maximizes or restores, the pane lies over the chat, its left edge moving across it (as a drag
/// The chat's box with the right pane's box beside it, a gap between them that resizes the
/// pane; or the pane's box over both, maximized. `shown`: how far the pane is slid in (0..1);
/// its box is revealed from its left edge by a slot growing to its width and the gap.
fn with_terminal(
    app: &mut SpaceApp,
    key: u64,
    body: AnyElement,
    shown: f32,
    window: &mut Window,
    cx: &mut Context<SpaceApp>,
) -> AnyElement {
    let chat_box = |body: AnyElement| panel().flex().flex_col().h_full().child(body);
    if app.terminals.pane(key).is_none() {
        return chat_box(body).flex_1().min_w_0().into_any_element();
    }
    let (max, _) = app.pane_max_at(cx);
    // Settled over the chat, or beside it; anything between is the maximize slide.
    let (full, beside) = (max >= 1., max <= 0.);
    let gap = size::PANEL_GAP;
    let width = px(app.pane_width(window));
    let chat = px(app.main_width(window)) - width - gap;
    let pane_view = terminal_pane(app, key, window, cx);
    let divider = div()
        .id("terminal-divider")
        .absolute()
        .top_0()
        .left(px(-2.))
        .w(gap + px(4.))
        .h_full()
        .cursor_col_resize()
        .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
            this.terminals.drag = Some((f32::from(e.position.x), this.terminals.width));
            cx.stop_propagation();
            cx.notify();
        }));
    let chat_box = chat_box(body).map(|d| if beside { d.flex_1().min_w_0() } else { d.flex_none().w(chat) }).when(full, |d| d.hidden());
    let pane = || side_panel().size_full().flex().flex_col();
    let pane_slot = if full {
        div().flex_1().min_w_0().h_full().child(pane().child(pane_view))
    } else if beside {
        // The pane's view holds still, anchored to the window's right: opening or closing it, the
        // chat's edge slides off it or back over it. The panel is what widens, so the moving edge
        // keeps its rounded corners and hairline.
        div()
            .relative()
            .flex_none()
            .h_full()
            .w((width + gap) * shown)
            .pl(gap)
            .child(pane().relative().child(div().absolute().top_0().right_0().h_full().w(width - px(2.)).flex().flex_col().child(pane_view)))
            .child(divider)
    } else {
        let pane = pane().child(pane_view);
        // Growing over the chat's box from the right.
        div().absolute().top_0().right_0().h_full().w(width + (chat + gap) * max).child(pane)
    };
    div().flex_1().min_w_0().h_full().flex().relative().child(chat_box).child(pane_slot).into_any_element()
}

/// The right pane: its tabs, then the one shown.
fn terminal_pane(app: &mut SpaceApp, key: u64, window: &mut Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    use crate::pane::PaneTab;
    use space_ui::components::right_pane::{StripHandlers, header};
    let handlers = StripHandlers {
        on_select: {
            let this = cx.entity().downgrade();
            Rc::new(move |ix, w, cx| {
                let _ = this.update(cx, |this, cx| this.select_pane_tab(ix, w, cx));
            })
        },
        on_close: {
            let this = cx.entity().downgrade();
            Rc::new(move |ix, w, cx| {
                let _ = this.update(cx, |this, cx| this.close_pane_tab(ix, w, cx));
            })
        },
        on_new: handler(cx, |this, w, cx| this.new_pane_tab(w, cx)),
        on_maximize: handler(cx, |this, _, cx| this.toggle_pane_maximized(cx)),
    };
    let (maximized, active, tab) = match app.terminals.pane(key) {
        Some(p) => (p.maximized, p.active, p.active_tab().cloned()),
        None => (false, 0, None),
    };
    if matches!(tab, Some(PaneTab::Launcher | PaneTab::Files | PaneTab::File(_))) {
        app.watch_shown_files(key, cx);
    }
    let content = match tab {
        None => div().flex_1().into_any_element(),
        Some(PaneTab::Launcher) => app.launcher_content(key, window, cx),
        Some(PaneTab::Files) => app.files_tree_content(key, cx),
        Some(PaneTab::File(path)) => app.file_content(key, &path, cx),
        Some(PaneTab::Terminal(id)) => terminal_content(app, key, &id, window, cx),
        Some(PaneTab::SideChat(side)) => crate::side_chat::side_chat_content(app, side, window, cx),
        Some(PaneTab::Changes) => app.changes_content(key, window, cx),
    };
    let tabs = app.strip_tabs(key);
    div().size_full().flex().flex_col().child(header(&tabs, active, maximized, &handlers, window, cx)).child(content).into_any_element()
}

/// A terminal tab: its terminal, or why there's none.
fn terminal_content(app: &mut SpaceApp, key: u64, id: &str, window: &mut Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    use space_ui::components::terminal::stopped_notice;
    let error = app.terminals.pane(key).and_then(|p| p.failed.get(id).cloned());
    let session = app.terminals.session(id);
    let stopped = session.as_ref().is_some_and(|s| s.state.lock().unwrap().stopped);
    match session {
        Some(s) if stopped => {
            let id = s.id.clone();
            stopped_notice(
                "The terminal plugin stopped, and this terminal's shell with it.",
                handler(cx, move |this, w, cx| this.restart_terminal(&id, w, cx)),
            )
            .into_any_element()
        }
        Some(s) => match app.terminal_view(&s.id, window, cx) {
            Some(view) => div().flex_1().min_h_0().child(view).into_any_element(),
            None => div().flex_1().into_any_element(),
        },
        None => {
            let body = match error {
                Some(e) => {
                    let id = id.to_string();
                    stopped_notice(e, handler(cx, move |this, w, cx| this.restart_terminal(&id, w, cx))).into_any_element()
                }
                None => div().p_3().text_size(text::SM).text_color(color::text_3()).child("Starting a shell…").into_any_element(),
            };
            div().key_context("PaneTab").track_focus(&app.pane_focus).flex_1().min_h_0().flex().child(body).into_any_element()
        }
    }
}

/// The main column: the transcript region (cached) over the composer region, or the trajectory
/// alone (it takes the whole height; no composer).
fn body(app: &SpaceApp) -> AnyElement {
    if app.current().is_none() {
        return div().flex_1().into_any_element();
    }
    let transcript = div().relative().flex_1().min_h_0().child(crate::regions::cached(&app.regions().transcript));
    if app.trajectory_shown() && app.trajectories.state.is_some() {
        return div().flex_1().min_h_0().flex().flex_col().child(transcript).into_any_element();
    }
    div().flex_1().min_h_0().flex().flex_col().child(transcript).child(app.regions().composer.clone()).into_any_element()
}

/// The sidebar region (`regions`).
pub(crate) fn sidebar_region(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    sidebar(app, window, cx)
}

/// The composer region (`regions`): the notices and the composer, at the foot of the column.
pub(crate) fn composer_region(app: &mut SpaceApp, _window: &mut Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    let app = &*app;
    let Some(thread) = app.current() else {
        return div().into_any_element();
    };
    let notices: Vec<AnyElement> = [agent_problem(app, thread, cx), mode_confirmation(app, thread, cx), app.banner.clone().map(|b| {
        banner(b, cx.listener(|this, _, _, cx| {
            this.banner = None;
            cx.notify();
        }))
        .into_any_element()
    })]
    .into_iter()
    .flatten()
    .collect();
    let composer = composer(app, thread, cx);
    let column = || div().w_full().max_w(size::CONTENT_MAX_W).flex().flex_col();

    let bottom = div()
        .flex_none()
        .w_full()
        .flex()
        .justify_center()
        .px_6()
        // The same as the gap between the composer's card and its controls row above it.
        .pb_2()
        .child(column().gap_2().children(notices).child(composer));

    bottom.into_any_element()
}

/// The transcript region (`regions`): the transcript with its find bar, the heading of a new
/// thread, or the trajectory.
pub(crate) fn transcript_region(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    let streaming = app.prepare_transcript(window, cx);
    app.transcript_streaming = streaming;
    let app = &*app;
    let Some(thread) = app.current() else {
        return div().into_any_element();
    };
    // A new thread: the line in the middle of the room above the composer, which is already
    // where it stays once the conversation starts.
    if thread.is_empty() {
        return div().id("empty-thread").size_full().flex().items_center().justify_center().px_6().child(empty_heading()).into_any_element();
    }

    if app.trajectory_shown()
        && let Some(view) = trajectory_view(app, cx)
    {
        // No composer here: the ledger gets the whole height. Esc goes back to the chat.
        return div()
            .track_focus(&app.trajectories.focus)
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                    this.toggle_trajectory(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(view)
            .into_any_element();
    }

    let view = transcript_view(app, thread, streaming, cx);
    let blocks = transcript_blocks(&view);
    drop(view);
    app.sync_transcript_list(thread.key, &blocks);
    // A find match in a block off screen: scroll to the block, so it's laid out and the match
    // can be revealed exactly once painted.
    if let Some(f) = app.find.as_ref().filter(|f| f.open && f.reveal.get())
        && let Some(m) = f.current_match()
        && let Some(k) = blocks.iter().position(|b| b.items.contains(&m.ix))
    {
        // On screen only if the list says so both ways (a block never laid out knows neither).
        let list = app.transcript_scroll.state();
        let shown = list.item_is_above_viewport(k) == Some(false) && list.item_is_below_viewport(k) == Some(false);
        if !shown {
            app.transcript_scroll.reveal_item(k);
        }
    }
    // Only the blocks on screen are built (docs/performance.md, Lists).
    let blocks = Rc::new(blocks);
    let this = cx.entity().downgrade();
    let transcript = FollowListArea::new(&app.transcript_scroll, move |k, window, cx| {
        this.update(cx, |app, cx| transcript_block_element(app, &blocks, k, window, cx)).unwrap_or_else(|_| div().into_any_element())
    })
    .fade(true)
    .button(true);

    // The find bar floats at the top right of the transcript.
    let find_bar = app.find.as_ref().filter(|f| f.open).map(|f| {
        let on_step: space_ui::components::find::StepHandler = {
            let this = cx.entity().downgrade();
            Rc::new(move |forward, w, cx| {
                let _ = this.update(cx, |this, cx| this.find_step(forward, w, cx));
            })
        };
        let on_close: space_ui::components::find::CloseHandler = {
            let this = cx.entity().downgrade();
            Rc::new(move |w, cx| {
                let _ = this.update(cx, |this, cx| this.close_find(true, w, cx));
            })
        };
        div().absolute().top_2().right_4().child(find_bar(&f.input, f.count(cx), on_step, on_close))
    });
    // Where a selection must end to be quoted.
    let area = app.transcript_area.clone();
    let measure = canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full();
    let transcript = div().relative().flex_1().min_h_0().flex().flex_col().child(measure).child(transcript).children(find_bar);

    transcript.size_full().into_any_element()
}

/// Block `k` of the shown thread's transcript, centred in the column (the first with room above
/// it, the last with room for the bottom fade), for the transcript's list.
fn transcript_block_element(app: &mut SpaceApp, blocks: &[space_ui::components::transcript::Block], k: usize, window: &mut Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    if let (Some(key), Some(block)) = (app.selected, blocks.get(k)) {
        app.make_replies(key, block.items.clone(), cx);
    }
    let app = &*app;
    let (Some(thread), Some(block)) = (app.current(), blocks.get(k)) else {
        return div().into_any_element();
    };
    let view = transcript_view(app, thread, app.transcript_streaming, cx);
    let el = transcript_block(&view, block, window, cx);
    let column = div()
        .w_full()
        .max_w(size::CONTENT_MAX_W)
        .flex()
        .flex_col()
        .when(k == 0, |d| d.pt_6())
        .when(k + 1 == blocks.len(), |d| d.pb(size::SCROLL_FADE_H))
        .child(el);
    div().w_full().flex().justify_center().px_6().child(column).into_any_element()
}

/// What the transcript of `thread` shows, and what its controls do.
fn transcript_view<'a>(app: &'a SpaceApp, thread: &'a Thread, streaming: Option<(usize, usize)>, cx: &mut Context<SpaceApp>) -> TranscriptView<'a> {
    let this = cx.entity().downgrade();
    let (this2, this3, this4) = (this.clone(), this.clone(), this.clone());
    TranscriptView {
        state: &thread.state,
        key: thread.key,
        expanded: &thread.expanded,
        thought_secs: &thread.thought_secs,
        queued: thread.queued.as_ref().map(|q| {
            let extras = UserExtras {
                attachments: q.attachments.as_slice(),
                pics: q.images.iter().map(queued_pic).collect(),
                unsaved_texts: q.pastes.iter().map(|p| p.chars).collect(),
                quote: q.quote.as_deref(),
                ..Default::default()
            };
            (q.text.as_str(), extras)
        }),
        on_toggle: Rc::new(move |ix, _, cx| {
            let _ = this.update(cx, |this, cx| this.toggle_expanded(ix, cx));
        }),
        on_answer: Rc::new(move |rid, decision, _, cx| {
            let _ = this2.update(cx, |this, cx| this.answer_permission(rid, decision, cx));
        }),
        on_open_image: Some(Rc::new(move |pics, ix, w, cx| {
            let _ = this3.update(cx, |this, cx| this.open_viewer(pics, ix, w, cx));
        })),
        on_open_text: {
            let this = cx.entity().downgrade();
            Some(Rc::new(move |text, w, cx| {
                let _ = this.update(cx, |this, cx| this.open_sent_paste(text, w, cx));
            }))
        },
        now_ms: crate::app::now_ms(),
        copied: app.copied.as_deref(),
        usage_open: app.usage_open.as_deref(),
        actions: ActionHandlers {
            on_copy: {
                let this = cx.entity().downgrade();
                Rc::new(move |row, text, _, cx| {
                    let _ = this.update(cx, |this, cx| this.copy_message(row.to_string(), text.to_string(), cx));
                })
            },
            on_usage: {
                let this = cx.entity().downgrade();
                Rc::new(move |row, _, cx| {
                    let _ = this.update(cx, |this, cx| this.show_usage(row.map(|r| r.to_string()), cx));
                })
            },
            on_edit: Some({
                let this = cx.entity().downgrade();
                Rc::new(move |ix, w, cx| {
                    let _ = this.update(cx, |this, cx| this.start_edit(ix, w, cx));
                })
            }),
            on_rewind: Some({
                let this = cx.entity().downgrade();
                Rc::new(move |ix, w, cx| {
                    let _ = this.update(cx, |this, cx| this.rewind_at(ix, w, cx));
                })
            }),
        },
        sections: &thread.sections,
        on_toggle_section: Rc::new(move |start, open, _, cx| {
            let _ = this4.update(cx, |this, cx| this.toggle_section(start, open, cx));
        }),
        streaming,
        replies: &app.replies.states,
        find: app.find.as_ref().filter(|f| f.open).map(|f| FindMarks {
            user: &f.user,
            current: f.current_match().map(|m| (m.ix, m.range.clone())),
            reveal: f.reveal.clone(),
        }),
        on_continue: (!thread.state.running).then(|| {
            let this = cx.entity().downgrade();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.continue_turn(cx));
            }) as space_ui::components::transcript::ContinueHandler
        }),
        on_reveal: {
            let scroll = app.transcript_scroll.clone();
            let transcript = app.regions().transcript.entity_id();
            Some(Rc::new(move |bounds, _, cx| {
                scroll.reveal(bounds);
                cx.notify(transcript);
            }))
        },
        rewind: RewindMarks {
            can: app.rewindable(thread),
            editing: app.rewind.editor.as_ref().filter(|ed| ed.key == thread.key).and_then(|ed| Some((thread.state.message_index(&ed.message_id)?, &ed.input))),
            picked: app.picked(thread),
        },
    }
}

/// The streaming reply of `thread`, if a turn is running and its last item is a reply: its index
/// and how much of it to show now (asking for the next frame while more is to come).
pub(crate) fn streaming_reply(app: &SpaceApp, thread: &Thread, window: &mut Window, cx: &mut Context<SpaceApp>) -> Option<(usize, usize)> {
    let mut reveal = app.stream_reveal.borrow_mut();
    let last = thread.state.items.len().checked_sub(1);
    let text = match (thread.state.running, last.and_then(|i| thread.state.items.get(i))) {
        (true, Some(space_core::TranscriptItem::Agent(text))) => text,
        _ => {
            reveal.idle(thread.key);
            return None;
        }
    };
    let clock = space_ui::clock::AnimationClock::global(cx);
    let instant = cx.reduce_motion() || clock.pinned().is_some() || clock.is_out_of_sight();
    let (shown, more) = reveal.advance(thread.key, last?, text, clock.now(), instant);
    if more {
        #[allow(clippy::disallowed_methods, reason = "the stream reveal, in the transcript region only, while text is still to show")]
        window.request_animation_frame();
    }
    Some((last?, shown))
}

/// The trajectory view of the selected thread (`None` until its state exists).
fn trajectory_view(app: &SpaceApp, cx: &mut Context<SpaceApp>) -> Option<AnyElement> {
    let state = app.trajectories.state.as_ref()?;
    // Offered whenever the agent says how (also while it works: the copy is taken when it runs).
    let continue_in = app.current().and_then(|t| t.state.status.continue_in.clone());
    let this = cx.entity().downgrade();
    let h = TrajectoryHandlers {
        on_select: {
            let this = this.clone();
            Rc::new(move |id, _, cx| {
                let _ = this.update(cx, |this, cx| this.select_trajectory_row(id, cx));
            })
        },
        on_close_inspector: handler(cx, |this, _, cx| this.close_trajectory_inspector(cx)),
        on_toggle_fold: {
            let this = this.clone();
            Rc::new(move |key, _, cx| {
                let _ = this.update(cx, |this, cx| this.toggle_trajectory_fold(key, cx));
            })
        },
        on_fold_all: {
            let this = this.clone();
            Rc::new(move |scope, _, cx| {
                let _ = this.update(cx, |this, cx| this.fold_all_trajectory(scope, cx));
            })
        },
        on_duration_mode: {
            let this = this.clone();
            Rc::new(move |mode, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_trajectory_mode(mode, cx));
            })
        },
        on_range: {
            let this = this.clone();
            Rc::new(move |range, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_trajectory_range(range, cx));
            })
        },
        on_load_earlier: handler(cx, |this, _, cx| this.load_earlier_trajectory(cx)),
        on_copy: Rc::new(|text, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()))),
        on_continue: {
            let this = this.clone();
            Rc::new(move |command, _, cx| {
                let _ = this.update(cx, |this, cx| this.copy_message(CONTINUE_IN.into(), command.to_string(), cx));
            })
        },
        on_open_image: {
            let this = this.clone();
            Rc::new(move |pics, ix, w, cx| {
                let _ = this.update(cx, |this, cx| this.open_trajectory_images(pics, ix, w, cx));
            })
        },
    };
    Some(
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                TrajectoryView::new(state.page.clone(), &state.scroll)
                    .selected(state.selected.clone(), state.detail.clone())
                    .folds(state.folds.clone())
                    .search(&app.trajectories.search, state.matches.clone())
                    .mode(state.mode)
                    .range(state.range)
                    .now(crate::app::now_ms())
                    .map(|v| match continue_in {
                        Some(c) => v.continue_in(c.app, c.command, app.copied.as_deref() == Some(CONTINUE_IN)),
                        None => v,
                    })
                    .handlers(h),
            )
            .into_any_element(),
    )
}

/// The Settings page, centered in a scrolling column like the transcript.
fn settings(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>) -> AnyElement {
    let fields = plugin_fields(app, window, cx);
    let plugin_rows = plugin_rows(app);
    let app = &*app;
    let catalog = match &app.agent_models {
        Some(models) => Catalog::Ready { models: models.clone(), levels: app.agent_levels.clone().unwrap_or_default() },
        None if app.agent_id.is_none()
            || matches!(app.agent_status, PluginStatus::Crashed(_) | PluginStatus::NotStarted(_) | PluginStatus::Stopped) =>
        {
            Catalog::Unavailable
        }
        None => Catalog::Loading,
    };
    let this = cx.entity().downgrade();
    let handlers = SettingsHandlers {
        on_model: {
            let this = this.clone();
            Rc::new(move |model, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_default_model(model, cx));
            })
        },
        on_thinking: Rc::new(move |level, _, cx| {
            let _ = this.update(cx, |this, cx| this.set_default_thinking(level, cx));
        }),
        on_allow: handler(cx, |this, _, cx| this.allow_notifications(cx)),
        on_open_system_settings: Rc::new(|_, _| crate::notify::open_system_settings()),
        on_mode: {
            let this = cx.entity().downgrade();
            Rc::new(move |mode, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_default_mode(mode, cx));
            })
        },
        on_save_field: {
            let this = cx.entity().downgrade();
            Rc::new(move |plugin, key, w, cx| {
                let _ = this.update(cx, |this, cx| this.save_plugin_setting(plugin, key, SaveKind::Checked, w, cx));
            })
        },
        on_save_anyway: {
            let this = cx.entity().downgrade();
            Rc::new(move |plugin, key, w, cx| {
                let _ = this.update(cx, |this, cx| this.save_plugin_setting(plugin, key, SaveKind::Anyway, w, cx));
            })
        },
        on_clear_field: {
            let this = cx.entity().downgrade();
            Rc::new(move |plugin, key, w, cx| {
                let _ = this.update(cx, |this, cx| this.save_plugin_setting(plugin, key, SaveKind::Clear, w, cx));
            })
        },
        on_toggle_field: {
            let this = cx.entity().downgrade();
            Rc::new(move |plugin, key, on, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_plugin_value(plugin, key, Some(on.to_string()), cx));
            })
        },
        on_choose_field: {
            let this = cx.entity().downgrade();
            Rc::new(move |plugin, key, value, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_plugin_value(plugin, key, value, cx));
            })
        },
        on_plugin_enabled: {
            let this = cx.entity().downgrade();
            Rc::new(move |plugin, on, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_plugin_enabled(plugin, on, cx));
            })
        },
        on_plugin_approval: {
            let this = cx.entity().downgrade();
            Rc::new(move |plugin, approved, _, cx| {
                let _ = this.update(cx, |this, cx| this.answer_plugin_approval(plugin, approved, cx));
            })
        },
        on_swipe: {
            let this = cx.entity().downgrade();
            Rc::new(move |ix, _, cx| {
                let pane = crate::settings::SwipePane::ALL.get(ix).copied().unwrap_or_default();
                let _ = this.update(cx, |this, cx| this.set_swipe_pane(pane, cx));
            })
        },
        on_keep_done: {
            let this = cx.entity().downgrade();
            Rc::new(move |days, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_keep_done_days(days, cx));
            })
        },
        on_mobile: {
            let this = cx.entity().downgrade();
            Rc::new(move |on, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_mobile(on, cx));
            })
        },
        on_mobile_check: {
            let this = cx.entity().downgrade();
            Rc::new(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.mobile_check(cx));
            })
        },
        on_mobile_pair: {
            let this = cx.entity().downgrade();
            Rc::new(move |show, _, cx| {
                let _ = this.update(cx, |this, cx| this.mobile_pair(show, cx));
            })
        },
        on_mobile_forget: {
            let this = cx.entity().downgrade();
            Rc::new(move |id, _, cx| {
                let _ = this.update(cx, |this, cx| this.mobile_forget(id.to_string(), cx));
            })
        },
        on_open_link: Rc::new(|url, _, _| crate::app::open_url(url.to_string())),
    };
    let s = &app.settings.settings;
    let page = SettingsPage::new(catalog)
        .when(app.saving_threads(), |p| p.keep_done(s.threads.keep_done()))
        .swipe(s.trackpad.swipe.index())
        .model(s.new_threads.model.clone().map(|m| (m.provider, m.id)))
        .thinking(s.new_threads.thinking_level.clone())
        .permission(app.permission)
        .modes(app.permission_modes.clone(), s.new_threads.permission_mode.clone())
        .fields(fields)
        .plugins(plugin_rows)
        .build(space_core::build_info::current().version.clone(), space_core::build_info::current().detail())
        .mobile(mobile_view(app))
        .tab(app.current_settings_tab())
        .handlers(handlers);
    div()
        .id("settings")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            div()
                .w_full()
                .flex()
                .justify_center()
                .px_6()
                .child(div().w_full().max_w(size::CONTENT_MAX_W).pt_8().pb_12().child(page)),
        )
        .into_any_element()
}

/// Space on your phone, for Settings ▸ Mobile: with the pairing link drawn as a QR code.
fn mobile_view(app: &SpaceApp) -> space_ui::components::settings::MobileView {
    let state = app.host.mobile();
    let qr = state.pairing.as_ref().and_then(|p| qrcodegen::QrCode::encode_text(&p.link, qrcodegen::QrCodeEcc::Medium).ok()).map(|qr| {
        (0..qr.size()).map(|y| (0..qr.size()).map(|x| qr.get_module(x, y)).collect()).collect()
    });
    space_ui::components::settings::MobileView { state, qr, now_ms: crate::app::now_ms() }
}

/// The fields of every plugin with settings that's on, each plugin's together, with the inputs
/// of typed ones.
fn plugin_fields(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>) -> Vec<FieldView> {
    let shown: Vec<(String, Vec<space_core::SettingState>)> =
        app.shown_plugin_settings().map(|(id, states)| (id.clone(), states.clone())).collect();
    let mut fields = Vec::new();
    for (plugin_id, states) in shown {
        for st in states {
            let value = st.value.as_deref().or(st.field.default.as_deref());
            let control = match st.field.kind {
                SettingKind::Switch => FieldControl::Switch(value == Some("true")),
                SettingKind::Model => {
                    FieldControl::Model(ModelChoice { chosen: st.value.clone(), models: app.agent_models.clone().unwrap_or_default() })
                }
                SettingKind::Days => FieldControl::Days(value.and_then(|v| v.trim().parse().ok()).and_then(round_days)),
                SettingKind::Text | SettingKind::Secret => {
                    let secret = st.field.kind == SettingKind::Secret;
                    let placeholder = match (secret, st.set) {
                        (true, true) => "Enter a new key to replace it".to_string(),
                        _ => st.field.placeholder.clone().unwrap_or_default(),
                    };
                    let (input, shown) = app
                        .setting_inputs
                        .entry((plugin_id.clone(), st.field.key.clone()))
                        .or_insert_with(|| (cx.new(|cx| InputState::new(window, cx).masked(secret)), None));
                    if shown.as_deref() != Some(placeholder.as_str()) {
                        input.update(cx, |s, cx| s.set_placeholder(placeholder.clone(), window, cx));
                        *shown = Some(placeholder);
                    }
                    FieldControl::Text(TextField {
                        secret,
                        set: st.set,
                        input: input.clone(),
                        check: app.field_checks.get(&(plugin_id.clone(), st.field.key.clone())).cloned().unwrap_or_default(),
                        status: st.set.then(|| app.plugin_health(&plugin_id)).flatten(),
                    })
                }
            };
            fields.push(FieldView {
                plugin_id: plugin_id.clone(),
                key: st.field.key.clone(),
                label: st.field.label.clone().into(),
                description: st.field.description.clone().into(),
                page: st.field.page.into(),
                control,
            });
        }
    }
    fields
}

/// Every plugin, with what it's doing; service plugins can be turned off.
fn plugin_rows(app: &SpaceApp) -> Vec<PluginRow> {
    app.host
        .plugins()
        .into_iter()
        .map(|p| {
            let agent = p.manifest.is_agent();
            let enabled = !app.host.is_disabled(p.id());
            let status = if agent {
                (app.agent_id.as_deref() == Some(p.id())).then_some(&app.agent_status)
            } else {
                app.plugin_status.get(p.id())
            };
            let approval = app.host.approval(p.id());
            let status = match (enabled, status) {
                (false, _) => "Off".to_string(),
                (true, _) if approval == Approval::Pending => "Needs your approval".into(),
                (true, _) if approval == Approval::Denied => "Not approved".into(),
                (true, Some(PluginStatus::Running)) => "Running".into(),
                (true, _) if agent && app.agent_asleep => "Asleep".into(),
                (true, Some(PluginStatus::Starting)) => "Starting…".into(),
                (true, Some(PluginStatus::Crashed(m))) => format!("Exited: {}", format::one_line(m)),
                (true, Some(PluginStatus::NotStarted(m))) => format!("Not started: {}", format::one_line(m)),
                (true, _) => "Not running".into(),
            };
            PluginRow {
                id: p.id().to_string(),
                name: p.manifest.name.clone().into(),
                description: match (approval, p.source) {
                    (Approval::Pending | Approval::Denied, PluginSource::User) => format!("From ~/.space/plugins. {}", p.manifest.description),
                    (Approval::Pending | Approval::Denied, _) => format!("From this project's .space/plugins. {}", p.manifest.description),
                    _ => p.manifest.description.clone(),
                }
                .trim_end()
                .to_string()
                .into(),
                agent,
                required: p.manifest.required,
                enabled,
                status: status.into(),
                approval: matches!(approval, Approval::Pending | Approval::Denied).then(|| PluginApproval {
                    permissions: p.manifest.permissions().iter().map(|perm| grants::describe(perm).into()).collect(),
                    denied: approval == Approval::Denied,
                }),
            }
        })
        .collect()
}

/// "Switch this thread to <mode>?" while a mode waits for confirmation.
fn mode_confirmation(app: &SpaceApp, thread: &Thread, cx: &mut Context<SpaceApp>) -> Option<AnyElement> {
    let (key, id) = app.pending_confirm.as_ref()?;
    if *key != thread.key {
        return None;
    }
    let entry = app.permission_modes.iter().find(|e| &e.id == id)?;
    let message = entry.confirm.clone().unwrap_or_default();
    let card = confirm_card(
        message,
        format!("Use {}", entry.name),
        cx.listener(|this, _, _, cx| this.confirm_mode(true, cx)),
        cx.listener(|this, _, _, cx| this.confirm_mode(false, cx)),
    );
    Some(card.into_any_element())
}

fn composer(app: &SpaceApp, thread: &Thread, cx: &mut Context<SpaceApp>) -> AnyElement {
    let configure = {
        let this = cx.entity().downgrade();
        Rc::new(move |request, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.configure(request, cx));
        })
    };
    let remove = {
        let this = cx.entity().downgrade();
        Rc::new(move |ix, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.remove_attachment(ix, cx));
        })
    };
    let pick_dir = {
        let this = cx.entity().downgrade();
        Rc::new(move |dir, w: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.set_thread_dir(dir, w, cx));
        })
    };
    let handlers = ComposerHandlers {
        on_send: handler(cx, |this, w, cx| this.send(w, cx)),
        on_send_after_step: handler(cx, |this, w, cx| this.send_after_step(w, cx)),
        on_queued: {
            let this = cx.entity().downgrade();
            Rc::new(move |ix, action, w: &mut Window, cx: &mut App| {
                use space_ui::components::composer::QueuedAction;
                let action = match action {
                    QueuedAction::Edit => crate::queue::PendingAction::Edit,
                    QueuedAction::Remove => crate::queue::PendingAction::Remove,
                    QueuedAction::SendNow => crate::queue::PendingAction::SendNow,
                };
                let _ = this.update(cx, |this, cx| this.pending_action(ix, action, w, cx));
            })
        },
        on_stop: handler(cx, |this, _, cx| this.cancel(cx)),
        on_attach: handler(cx, |this, _, cx| this.attach_files(cx)),
        on_focus: handler(cx, |this, w, cx| this.focus_composer(w, cx)),
        on_remove_attachment: remove,
        on_pick_dir: pick_dir,
        on_choose_folder: handler(cx, |this, w, cx| this.choose_folder(w, cx)),
        on_configure: configure,
        on_mode: {
            let this = cx.entity().downgrade();
            Rc::new(move |id, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.set_mode(id, cx));
            })
        },
        on_blocker_action: {
            let this = cx.entity().downgrade();
            Rc::new(move |action, w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.blocker_action(&action, w, cx));
            })
        },
        on_remove_image: {
            let this = cx.entity().downgrade();
            Rc::new(move |ix, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.remove_image(ix, cx));
            })
        },
        on_open_paste: {
            let this = cx.entity().downgrade();
            Rc::new(move |ix, w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.open_draft_paste(ix, w, cx));
            })
        },
        on_remove_paste: {
            let this = cx.entity().downgrade();
            Rc::new(move |ix, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.remove_paste(ix, cx));
            })
        },
        on_remove_quote: handler(cx, |this, _, cx| this.remove_quote(cx)),
        on_recall: {
            let this = cx.entity().downgrade();
            // The `/` menu's selection first, then the sent messages.
            Rc::new(move |step, w: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.step_command(step, cx) || this.recall(step, w, cx)).unwrap_or(false)
            })
        },
        on_paste: {
            let this = cx.entity().downgrade();
            Rc::new(move |item: &ClipboardItem, _: &mut Window, cx: &mut App| this.update(cx, |this, cx| this.paste(item, cx)).unwrap_or(false))
        },
        on_plan: {
            let this = cx.entity().downgrade();
            Rc::new(move |open, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(t) = this.selected.and_then(|k| this.thread_mut(k)) {
                        t.plan_open = open;
                    }
                    cx.notify();
                });
            })
        },
        on_context: {
            let this = cx.entity().downgrade();
            Rc::new(move |open, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.show_usage(open.then(|| CONTEXT_PANEL.to_string()), cx));
            })
        },
        on_menu: {
            let this = cx.entity().downgrade();
            Rc::new(move |menu, w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    this.show_usage(menu.map(menu_slot), cx);
                    match menu {
                        // The folder menu: the branch as it is now; its page loads the list.
                        Some(ComposerMenu::Folder(FolderPage::Root)) => this.refresh_branch(),
                        Some(ComposerMenu::Folder(FolderPage::Branches)) => this.open_branch_page(w, cx),
                        _ => {}
                    }
                    this.left_branch_page(w, cx);
                });
            })
        },
        on_branch: {
            let this = cx.entity().downgrade();
            Rc::new(move |name, w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.switch_branch(name, false, w, cx));
            })
        },
        on_new_branch: {
            let this = cx.entity().downgrade();
            Rc::new(move |name, w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.switch_branch(name, true, w, cx));
            })
        },
        on_command: {
            let this = cx.entity().downgrade();
            Rc::new(move |name, w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.run_command(&name, w, cx));
            })
        },
        on_complete_command: {
            let this = cx.entity().downgrade();
            Rc::new(move |w: &mut Window, cx: &mut App| this.update(cx, |this, cx| this.complete_command(w, cx)).unwrap_or(false))
        },
        on_close_commands: handler(cx, |this, _, cx| {
            this.close_command_menu(cx);
        }),
    };
    let mode = app
        .effective_mode(thread)
        .map(|current| ModeChoice { entries: app.permission_modes.clone(), current });
    let blocker = app.blocker(thread).map(|b| ComposerBlocker {
        times: format::attempt_times(b.last_attempt_ms, b.next_attempt_ms, crate::app::now_ms()).map(Into::into),
        text: b.text.into(),
        actions: b.actions.into_iter().map(|a| (a.label.into(), a.action.into())).collect(),
    });
    let can_steer = thread.session.as_ref().is_some_and(|s| s.agent().can_steer());
    let queued_messages = thread
        .pending
        .iter()
        .map(|p| space_ui::components::composer::QueuedView {
            text: p.message.text.clone().into(),
            after_step: p.when == crate::queue::When::Step,
            extras: p.message.attachments.len() + p.message.images.len() + p.message.pastes.len() + usize::from(p.message.quote.is_some()),
        })
        .collect();
    Composer::new("composer", &app.input)
        .commands(app.command_menu(cx))
        .running(thread.state.running)
        .queued(thread.queued.is_some())
        .plan(thread.shown_plan().map(|entries| (entries.to_vec(), thread.plan_open)))
        .queued_messages(queued_messages)
        .after_step(app.cmd_held && can_steer && thread.state.running)
        .attachments(thread.attachments.clone())
        .images(thread.images.iter().map(|i| i.pic().map(|p| p.src)).collect())
        .pastes(thread.pastes.iter().map(|p| p.chars).collect())
        .quote(thread.quote.clone().map(Into::into))
        .controls(ComposerControls {
            cwd: thread.cwd.clone(),
            // Only the folder menu lists them, and it's open only on a new thread.
            dirs: if thread.is_empty()
                && matches!(app.usage_open.as_deref(), Some(crate::branches::FOLDER_MENU | crate::branches::BRANCH_PAGE))
            {
                app.recent_dirs()
            } else {
                Vec::new()
            },
            thread_empty: thread.is_empty(),
            branch: app.branch_choice(thread, cx),
            status: {
                // A thread not loaded yet offers what the agent offers now, not what it saved.
                let mut status = thread.state.status.clone();
                if thread.live_session().is_none() {
                    status.available_models = app.agent_models.clone().or(status.available_models);
                    status.thinking_levels = app.agent_levels.clone().or(status.thinking_levels);
                }
                status
            },
            // Without a live session (a saved thread not loaded yet, a sleeping agent) the choice
            // is kept on the thread and applied when its session is loaded. A new thread's first
            // session gets Settings' defaults instead, so it waits for its session.
            locked: thread.state.running
                || thread.creating
                || (thread.live_session().is_none() && thread.is_empty() && !app.agent_asleep),
            mode,
            blocker,
            stats: app.host.has_trajectory().then(|| app.trajectories.stats.get(&thread.id).cloned()).flatten(),
            context_open: app.usage_open.as_deref() == Some(CONTEXT_PANEL),
            menu: app.usage_open.as_deref().and_then(composer_menu),
        })
        .handlers(handlers)
        .into_any_element()
}


/// `copied` just after "Continue in Claude Code" was clicked.
const CONTINUE_IN: &str = "trajectory:continue-in";

/// `usage_open` while the context ring's panel is open (rows use their ids).
const CONTEXT_PANEL: &str = "composer:context";

/// `usage_open` while one of the composer's menus is open.
fn menu_slot(menu: ComposerMenu) -> String {
    match menu {
        ComposerMenu::Folder(FolderPage::Root) => crate::branches::FOLDER_MENU,
        ComposerMenu::Folder(FolderPage::Branches) => crate::branches::BRANCH_PAGE,
        ComposerMenu::Mode => "composer:mode",
        ComposerMenu::Model(PickerPane::Root) => "composer:picker",
        ComposerMenu::Model(PickerPane::Models) => "composer:picker:models",
        ComposerMenu::Model(PickerPane::Efforts) => "composer:picker:efforts",
    }
    .into()
}

pub(crate) fn composer_menu(slot: &str) -> Option<ComposerMenu> {
    [PickerPane::Root, PickerPane::Models, PickerPane::Efforts]
        .map(ComposerMenu::Model)
        .into_iter()
        .chain([ComposerMenu::Folder(FolderPage::Root), ComposerMenu::Folder(FolderPage::Branches), ComposerMenu::Mode])
        .find(|m| menu_slot(*m) == slot)
}

/// The agent could not start or exited: say so, with Restart.
fn agent_problem(app: &SpaceApp, thread: &Thread, cx: &mut Context<SpaceApp>) -> Option<AnyElement> {
    // claude-agent drives the Claude Code CLI; without it nothing works.
    if app.agent_id.as_deref() == Some("claude-agent") && !app.claude_cli {
        let message = "Space needs the Claude CLI: install it (brew install --cask claude-code) and run `claude` once to sign in.";
        return Some(problem_card(message, Some(click(cx, |this, _, cx| this.restart_agent(cx)))).into_any_element());
    }
    let message = match (&app.agent_status, &thread.error) {
        (PluginStatus::Crashed(msg), _) => format!("The agent exited: {}", format::one_line(msg)),
        (PluginStatus::NotStarted(msg), _) => format!("The agent can't run: {}", format::one_line(msg)),
        (_, Some(err)) => format!("Couldn't start a session: {}", format::one_line(err)),
        (_, None) if app.agent_id.is_none() => "No agent plugin is installed.".to_string(),
        _ => return None,
    };
    let restart = app.agent_id.is_some().then(|| click(cx, |this, _, cx| this.restart_agent(cx)));
    Some(problem_card(message, restart).into_any_element())
}

