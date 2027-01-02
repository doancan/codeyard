//! Workbench: rendering: status bar.

use super::*;
use crate::status_items::StatusItem;

/// Status bar entries: icon size, gap between icon and label, and horizontal padding of the hover area.
const SB_ICON: f32 = 16.;
const SB_GAP: f32 = 5.;
const SB_PAD: f32 = 8.;
/// Room for the longest label the update button has in Turkish ("Güncellemek için yeniden başlat", about 182 px).
const UPDATE_LABEL_MAX_W: f32 = 200.;
/// Room the notification bell takes: its icon, padding and a count of up to "99+".
const BELL_RESERVE: f32 = 64.;
/// The notice never gets less than this, so a short word still shows; the ellipsis does the rest.
const NOTICE_MIN: f32 = 48.;

impl Workbench {
    pub(super) fn status_bar(&self, p: &Palette, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let (remote_label, remote_bg, remote_fg, remote_icon) = match &self.remote.conn {
            Conn::Local => (crate::i18n::t("Local").to_string(), None, p.text_muted, "plug"),
            Conn::Connecting { alias, step } => {
                // The separate server panel on the left is gone; the connection step shows here.
                let phase = match step.load(std::sync::atomic::Ordering::Relaxed) {
                    s if s == host::ssh::Step::Downloading as u8 => format!(" ({})", crate::i18n::t("server downloading agent")),
                    s if s == host::ssh::Step::Uploading as u8 => format!(" ({})", crate::i18n::t("uploading agent")),
                    s if s == host::ssh::Step::Starting as u8 => format!(" ({})", crate::i18n::t("starting")),
                    _ => String::new(),
                };
                (format!("{}{phase}", crate::i18n::tf("Connecting to {}…", &[alias])), None, p.text, "loader")
            }
            Conn::Connected { alias } => (format!("ssh://{alias}"), Some(p.accent), p.on_accent, "server"),
            Conn::Reconnecting { alias, attempt } => (crate::i18n::tf("Reconnecting to {}… (attempt {})", &[alias, attempt]), None, p.warning, "loader"),
            Conn::Failed { alias, .. } => (crate::i18n::tf("{}: connection failed", &[alias]), Some(p.danger), p.on_accent, "circle-x"),
        };
        // One rhythm for every entry: same icon size, same icon-to-text gap, same side padding.
        let item = || div().flex().flex_none().items_center().gap(px(SB_GAP)).px(px(SB_PAD)).min_w(px(28.)).h_full().relative();
        // A status bar control for assistive technology: its name and what a click on it does.
        let weak = cx.entity().downgrade();
        let ctl = |key: &'static str, label: String, f: fn(&mut Workbench, &mut Window, &mut Context<Workbench>)| {
            crate::a11y_controls::control(crate::a11y_controls::Control::button(crate::i18n::t("Status bar"), key, label, |_, _| {}).on_entity(weak.clone(), f))
        };
        let text = |key: &'static str, label: String| {
            crate::a11y_controls::control(crate::a11y_controls::Control::text(crate::i18n::t("Status bar"), key, accesskit::Role::Label, label))
        };
        let conflicts = self.active_editor().map_or(0, |e| e.read(cx).conflict_count());
        let editor_info = self.active_editor().map(|e| {
            let e = e.read(cx);
            let (l, col) = e.cursor_position();
            let pos = match (e.cursor_count(), e.selection_len()) {
                (n, _) if n > 1 => crate::i18n::tn("{} cursor", "{} cursors", n, &[]),
                (_, Some(n)) => crate::i18n::tf("Ln {}, Col {} ({} selected)", &[&l, &col, &n]),
                _ => crate::i18n::tf("Ln {}, Col {}", &[&l, &col]),
            };
            (pos, e.indent_label(), e.line_ending(), e.is_dirty(), e.is_saving(), e.language_label(), e.encoding().label())
        });
        let busy = usize::from(conflicts > 0)
            + usize::from(editor_info.as_ref().is_some_and(|info| info.3 || info.4))
            + usize::from(self.active_forwards() > 0)
            + usize::from(self.transfer_active().is_some());
        // Operational signals take priority over secondary editor metadata.
        let detail_width = width - busy as f32 * 140.;
        let labels = width >= 1100.;
        // What the notice can have: the bar without the items beside it (left ones, the resources button, and the editor's details
        // that show from these widths on).
        let notice_max =
            (width - 400. - BELL_RESERVE - if detail_width >= 720. { 120. } else { 0. } - if detail_width >= 1100. { 200. } else { 0. }).max(NOTICE_MIN);
        let branch = self.vcs.branch.clone();
        let restricted = self.restricted_root(cx).is_some();
        // Entries the user hid from the bar's context menu (`workbench.statusBar.hidden`).
        let hidden = cx.global::<Settings>().status_bar_hidden.clone();
        let shown = |item: StatusItem| !hidden.iter().any(|id| id == item.id());
        // Errors and notices with buttons go in the card at bottom right (error_toast); only plain info and warnings here.
        let notice = match &self.notice() {
            _ if self.toast_is_card() => None,
            Some(Notice::Info(m)) => Some((m.clone(), p.text_muted)),
            Some(Notice::Warning(m)) => Some((m.clone(), p.warning)),
            _ => None,
        };

        div()
            .id("status-bar")
            .relative()
            .debug_selector(|| "status-bar".into())
            .h(px(layout::STATUSBAR_H))
            .flex_none()
            .flex()
            .items_center()
            // The first and the last entry (Local, the bell) keep a little room from the window's edges.
            .px(px(theme::SPACE[2]))
            .bg(c(p.surface))
            .border_t_1()
            .border_color(c(p.border))
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .child(a11y::landmark(a11y::Landmark::Status, cx))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_status_bar_menu(ev.position, window, cx);
                }),
            )
            .when_some(self.roots.file_operation.clone(), |d, progress| {
                let processed = progress.completed.load(std::sync::atomic::Ordering::Acquire);
                let label = crate::i18n::tf("Files: {0}/{1}", &[&processed, &progress.total]);
                d.child(
                    item()
                        .id("file-operation-progress")
                        .cursor_pointer()
                        .child(ui::spinner("file-operation-spinner", SB_ICON, p.text_muted))
                        .child(ctl("file-operation-progress", format!("{label}. {}", crate::i18n::t("Cancel file operation")), |this, w, cx| {
                            this.cancel_file_operation(&CancelFileOperation, w, cx)
                        }))
                        .child(label)
                        .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Cancel file operation").into())).into())
                        .on_click(cx.listener(|this, _, window, cx| this.cancel_file_operation(&CancelFileOperation, window, cx))),
                )
            })
            .when(shown(StatusItem::Remote), |d| d.child(
                item()
                    .id("remote-indicator")
                    .relative()
                    .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Remote), cx))
                    .flex_shrink()
                    .cursor_pointer()
                    // A filled entry reaches the window's edge, whose rounded corner cuts it: no strip of the bar shows beside it.
                    .when_some(remote_bg, |d, bg| {
                        d.bg(c(bg)).when(self.roots.file_operation.is_none(), |d| d.ml(px(-theme::SPACE[2])).pl(px(SB_PAD + theme::SPACE[2])))
                    })
                    .text_color(c(remote_fg))
                    .child(if remote_icon == "loader" {
                        ui::spinner("remote-status", SB_ICON, remote_fg).into_any_element()
                    } else {
                        icon(remote_icon, SB_ICON, remote_fg).into_any_element()
                    })
                    .when(width >= 640., |d| d.child(div().min_w_0().max_w(px(180.)).truncate().child(remote_label)))
                    .when_some(
                        match &self.remote.conn {
                            Conn::Failed { message, .. } => Some(message.clone()),
                            Conn::Reconnecting { .. } => {
                                Some(crate::i18n::t("The connection dropped; trying to reconnect. Unsaved changes are kept.").to_string().into())
                            }
                            _ => None,
                        },
                        |d, tip| d.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into()),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.show_remote(&ShowRemote, w, cx))),
            ))
            .when(restricted, |d| {
                let tip = crate::i18n::t("Restricted Mode: tasks, debugging, and the project's terminal shell and language servers are switched off until you trust this folder. Click to manage trust.");
                // A soft warning tint with warning-coloured text: noticeable without being the loudest block in the window.
                let tint = crate::ui::tinted_bg(p.surface, p.warning, 0.20, p.warning);
                let (hover, fg) = ui::filled_button(tint, p.warning);
                d.child(
                    item()
                        .id("sb-restricted")
                        .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Restricted), cx))
                        .flex_shrink()
                        .cursor_pointer()
                        .h(px(layout::STATUSBAR_H - 8.))
                        .rounded(px(theme::radius::MD))
                        .mx(px(theme::SPACE[1]))
                        .bg(c(tint))
                        .text_color(c(fg))
                        .hover(move |d| d.bg(c(hover)))
                        .child(icon("lock", SB_ICON, fg))
                        .child(ctl("sb-restricted", format!("{}. {tip}", crate::i18n::t("Restricted Mode")), |this, w, cx| {
                            this.manage_workspace_trust(&ManageWorkspaceTrust, w, cx)
                        }))
                        .when(width >= 640., |d| d.child(div().min_w_0().truncate().child(crate::i18n::t("Restricted Mode"))))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.into())).into())
                        .on_click(cx.listener(|this, _, w, cx| this.manage_workspace_trust(&ManageWorkspaceTrust, w, cx))),
                )
            })
            .when_some(branch, |d, b| {
                let (ahead, behind) = self.git_status().map_or((0, 0), |s| (s.ahead, s.behind));
                let sync = crate::git::counts_label(ahead, behind);
                let unpublished = self.git_status().is_some_and(|s| s.branch.is_some() && s.upstream.is_none());
                // A star after the branch name: the working tree has changes that are not committed yet.
                let dirty = self.git_status().is_some_and(|s| !s.changes.is_empty());
                let running = self.vcs.sync.running == Some(sync_glue::Running::Sync);
                let tip = self.sync_tooltip();
                d.when(shown(StatusItem::Branch), |d| d.child(
                    item()
                        .id("sb-branch")
                        .relative()
                        .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Branch), cx))
                        .flex_shrink()
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(icon("git-branch", SB_ICON, p.text_muted))
                        .child(div().min_w_0().max_w(px(if width < 800. { 100. } else { 180. })).truncate().child(if dirty {
                            format!("{b}*")
                        } else {
                            b.to_string()
                        }))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(b.clone())).into())
                        .on_click(cx.listener(|this, _, window, cx| this.show_branch_picker(window, cx))),
                ))
                .when(shown(StatusItem::Sync), |d| d.child(
                    item()
                        .id("sb-sync")
                        .child(ctl("sb-sync", if sync.is_empty() { tip.to_string() } else { format!("{sync}. {tip}") }, |this, w, cx| {
                            this.git_sync_auto(w, cx)
                        }))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(if running {
                            ui::spinner("sb-sync-busy", SB_ICON, p.text_muted).into_any_element()
                        } else {
                            icon(if unpublished { "cloud-upload" } else { "refresh-cw" }, SB_ICON, p.text_muted).into_any_element()
                        })
                        // The counts are what tell you a sync is due, so they stay at every width, in the bar's own color.
                        .when(!sync.is_empty(), |d| d.child(div().max_w(px(96.)).truncate().child(sync)))
                        .when(labels && unpublished && !running, |d| d.child(crate::i18n::t("Publish Branch")))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .on_click(cx.listener(|this, _, window, cx| this.git_sync_auto(window, cx))),
                ))
            })
            .when(shown(StatusItem::Problems), |d| d.child({
                // Problems: error and warning counts (click: open the panel).
                let (errors, warnings) = self.problem_counts();
                let count = |glyph: &'static str, n: usize, color: u32| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(SB_GAP))
                        .child(icon(glyph, SB_ICON, if n > 0 { color } else { p.text_muted }))
                        .child(div().max_w(px(36.)).truncate().child(n.to_string()))
                };
                item()
                    .id("problems-indicator")
                    .relative()
                    .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Problems), cx))
                    .gap(px(SB_PAD))
                    .cursor_pointer()
                    .hover(|d| d.bg(c(p.surface_hover)))
                    .child(count("circle-x", errors, p.danger))
                    .child(count("alert", warnings, p.warning))
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(crate::i18n::tf("{0} errors, {1} warnings", &[&errors, &warnings]).into())).into())
                    .on_click(cx.listener(|this, _, w, cx| this.show_problems(&ShowProblems, w, cx)))
            }))
            .when(cx.global::<Settings>().tab_focus_mode, |d| {
                d.child(
                    item()
                        .id("sb-tab-focus")
                        .child(text("sb-tab-focus", crate::i18n::t("Tab Moves Focus").into()))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(crate::i18n::t("Tab Moves Focus"))
                        .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Tab and Shift+Tab move the focus out of the editor. Click to turn off.").into())).into())
                        .on_click(cx.listener(|this, _, w, cx| this.dispatch_now(&ToggleTabFocusMode, w, cx))),
                )
            })
            // `cyx dev`: this window runs an extension straight from the author's folder.
            .when(crate::ext::dev_dir().is_some(), |d| {
                d.child(
                    item()
                        .id("extension-dev")
                        .child(text("extension-dev", crate::i18n::t("Extension in development: it reloads when you save a file in its folder").into()))
                        .text_color(c(p.warning))
                        .child(crate::i18n::t("DEV"))
                        .tooltip(|_, cx| {
                            cx.new(|_| Tooltip(crate::i18n::t("Extension in development: it reloads when you save a file in its folder").into())).into()
                        }),
                )
            })
            .when(self.active_forwards() > 0 && width >= 800., |d| {
                let n = self.active_forwards();
                d.when(shown(StatusItem::Ports), |d| d.child(
                    item()
                        .id("ports-indicator")
                        .debug_selector(|| "ports-indicator".into())
                        .child(ctl("ports-indicator", crate::i18n::tf("{} forwarded", &[&n]), |this, w, cx| this.show_ports(&ShowPorts, w, cx)))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(icon("plug", SB_ICON, p.text_muted))
                        .child(div().child(n.to_string()))
                        .on_click(cx.listener(|this, _, w, cx| this.show_ports(&ShowPorts, w, cx))),
                ))
            })
            // The active settings profile; nothing is shown while the default profile is in use.
            .when_some(self.cfg.profile.clone().filter(|_| width >= 700.), |d, name| {
                let label = crate::i18n::tf("Profile: {}", &[&name]);
                let tip = crate::i18n::tf("Settings profile “{}”. Click to switch profiles.", &[&name]);
                let switch = |this: &mut Workbench, w: &mut Window, cx: &mut Context<Workbench>| {
                    this.switch_profile(&super::settings_ui::profiles_glue::SwitchProfile, w, cx)
                };
                d.when(shown(StatusItem::Profile), |d| d.child(
                    item()
                        .id("sb-profile")
                        .child(ctl("sb-profile", format!("{label}. {tip}"), switch))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(icon("sliders", SB_ICON, p.text_muted))
                        .child(div().max_w(px(140.)).truncate().child(name))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone().into())).into())
                        .on_click(cx.listener(move |this, _, w, cx| switch(this, w, cx))),
                ))
            })
            // `--no-extensions`: always said, so a missing theme or language is never a mystery.
            .when(crate::ext::turned_off(), |d| {
                d.child(
                    item()
                        .id("sb-extensions-off")
                        .debug_selector(|| "sb-extensions-off".into())
                        .child(ctl("sb-extensions-off", crate::i18n::t("Extensions off").into(), |this, w, cx| this.show_extensions(&ShowExtensions, w, cx)))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .text_color(c(p.warning))
                        .child(icon("blocks", SB_ICON, p.warning))
                        .child(div().max_w(px(120.)).truncate().child(crate::i18n::t("Extensions off")))
                        .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Started with --no-extensions: no extension is loaded.").into())).into())
                        .on_click(cx.listener(|this, _, w, cx| this.show_extensions(&ShowExtensions, w, cx))),
                )
            })
            .when_some(self.transfer_active().map(|t| t.status()), |d, text| {
                d.child(
                    item()
                        .id("sb-transfer")
                        .child(ctl("sb-transfer", format!("{text}. {}", crate::i18n::t("File transfer in progress. Click to cancel.")), |this, w, cx| {
                            this.ask_cancel_transfer(w, cx)
                        }))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .text_color(c(p.text))
                        .child(ui::spinner("transfer-progress", SB_ICON, p.text_muted))
                        .when(labels, |d| d.child(div().max_w(px(120.)).truncate().child(text)))
                        .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("File transfer in progress. Click to cancel.").into())).into())
                        .on_click(cx.listener(|this, _, w, cx| this.ask_cancel_transfer(w, cx))),
                )
            })
            .when_some(self.lsp.progress.clone().filter(|_| detail_width >= 1000. && shown(StatusItem::LanguageServer)), |d, t| {
                d.child(
                    item()
                        .flex_shrink()
                        .child(text("lsp-progress", t.to_string()))
                        .child(ui::spinner("lsp-progress", SB_ICON, p.text_muted))
                        .child(div().min_w_0().max_w(px(180.)).truncate().child(t)),
                )
            })
            .children(self.rust_status_item(p, width, cx).filter(|_| shown(StatusItem::Rust)))
            .children(self.rust_features_item(p, width, cx).filter(|_| shown(StatusItem::RustFeatures)))
            .children(self.continuous_status_item(p, cx).filter(|_| shown(StatusItem::ContinuousTests)))
            .child(
                div()
                    .debug_selector(|| "status-notice-area".into())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    // `w`, not `max_w`: the text is cut with an ellipsis only when its width is known as it is measured; a maximum is applied
                    // after the text was measured as wide as it is, and the box would just cut it off at its edge.
                    .when_some(notice, |d, (m, color)| d.child(div().debug_selector(|| "status-notice".into()).w(px(notice_max)).px(px(SB_PAD)).text_color(c(color)).truncate().child(m))),
            )
            .children(self.web_preview_status(p, cx).filter(|_| shown(StatusItem::WebPreview)))
            .children(self.extension_status_items(p, cx))
            .when_some(self.update_status_item(), |d, update| {
                let bg = super::view_update_glue::tone_color(update.tone, p);
                let (hover, fg) = ui::filled_button(bg, p.on_accent);
                let (label, tip) = (update.label.clone(), update.tip.clone());
                let name = format!("{label}. {tip}");
                let tooltip = tip.clone();
                // The ring sits in a slot around the button (2 px gap, 2 px line, keyboard only) and is measured against the bar it is drawn on.
                d.child(
                    ui::focus_slot(ui::ring_on(p, &[p.surface]), cx)
                        .id("sb-update")
                        .debug_selector(|| "sb-update".into())
                        .child(ctl("sb-update", name, |this, w, cx| this.click_update_button(w, cx)))
                        .track_focus(&self.update.button_focus)
                        .tab_index(0)
                        // A dialog is modal: Tab stays inside it.
                        .tab_stop(self.update.dialog == super::update_glue::Dialog::Closed)
                        .h_full()
                        .flex()
                        // The label gives way in a narrow window; the slot around the button keeps its room for the ring.
                        .flex_shrink()
                        .min_w_0()
                        .items_center()
                        .cursor_pointer()
                        .rounded(px(theme::radius::MD + 4.))
                        .child(
                            div()
                                .flex()
                                .flex_shrink()
                                .min_w_0()
                                .items_center()
                                .gap(px(SB_GAP))
                                .px(px(SB_PAD))
                                .h(px(layout::STATUSBAR_H - 10.))
                                .rounded(px(theme::radius::MD))
                                .bg(c(bg))
                                .text_color(c(fg))
                                .hover(move |d| d.bg(c(hover)))
                                .child(if update.icon == "loader" {
                                    ui::spinner("sb-update-busy", SB_ICON, fg).into_any_element()
                                } else {
                                    icon(update.icon, SB_ICON, fg).into_any_element()
                                })
                                .when(width >= 640., |d| d.child(div().min_w_0().max_w(px(UPDATE_LABEL_MAX_W)).truncate().child(label))),
                        )
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tooltip.clone())).into())
                        // gpui turns Enter/Space on a focused element into a click: a key handler here would run the action twice.
                        .on_click(cx.listener(|this, _, w, cx| this.click_update_button(w, cx))),
                )
            })
            .child(self.notifications_bell(p, cx))
            // macOS has the switches in its title bar; Windows and Linux have none there, so the panel's own button stays here.
            .when(!cfg!(target_os = "macos"), |d| {
                let key = Command { label: String::new(), run: Run::Action(Box::new(TogglePanel)) }.shortcut(cx);
                let tip: gpui::SharedString = match key {
                    Some(k) => format!("{} ({k})", crate::i18n::t("Toggle Panel")).into(),
                    None => crate::i18n::t("Toggle Panel").into(),
                };
                let tooltip = tip.clone();
                d.when(shown(StatusItem::Terminal), |d| d.child(
                    item()
                        .id("sb-terminal")
                        .child(ctl("sb-terminal", tip.to_string(), |this, w, cx| this.toggle_panel(&TogglePanel, w, cx)))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(icon("terminal", SB_ICON, if self.chrome.panel_open { p.text } else { p.text_muted }))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tooltip.clone())).into())
                        .on_click(cx.listener(|this, _, w, cx| this.toggle_panel(&TogglePanel, w, cx))),
                ))
            })
            .when(conflicts > 0, |d| {
                d.child(
                    item()
                        .id("sb-conflicts")
                        .debug_selector(|| "sb-conflicts".into())
                        .child(ctl(
                            "sb-conflicts",
                            format!("{}. {}", crate::i18n::tn("{} conflict", "{} conflicts", conflicts, &[]), crate::i18n::t("Go to the next merge conflict")),
                            |this, w, cx| this.next_conflict_from_status(w, cx),
                        ))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .text_color(c(p.warning))
                        .child(icon("git-compare", SB_ICON, p.warning))
                        .when(labels, |d| d.child(div().max_w(px(80.)).truncate().child(crate::i18n::tn("{} conflict", "{} conflicts", conflicts, &[]))))
                        .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Go to the next merge conflict").into())).into())
                        .on_click(cx.listener(|this, _, window, cx| this.next_conflict_from_status(window, cx))),
                )
            })
            // --- data ---
            .when_some(self.data_path_label(cx).filter(|_| detail_width >= 1000.), |d, label| {
                d.when(shown(StatusItem::DataPath), |d| d.child(
                    item()
                        .id("sb-data-path")
                        .child(ctl("sb-data-path", format!("{label}. {}", crate::i18n::t("Copy the path at the cursor")), |this, w, cx| {
                            this.data_copy_path(&DataCopyPath, w, cx)
                        }))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(div().max_w(px(140.)).truncate().child(label))
                        .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Copy the path at the cursor").into())).into())
                        .on_click(cx.listener(|this, _, window, cx| this.data_copy_path(&DataCopyPath, window, cx))),
                ))
            })
            .when_some(editor_info, |d, (pos, indent, eol, dirty, saving, language, encoding)| {
                d.when(saving, |d| {
                    d.child(
                        item()
                            .id("sb-saving")
                            .child(text("sb-saving", crate::i18n::t("Saving…").into()))
                            .child(ui::spinner("sb-saving", SB_ICON, p.text_muted))
                            .when(labels, |d| d.child(crate::i18n::t("Saving…")))
                            .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Saving…").into())).into()),
                    )
                })
                .when(dirty && !saving, |d| {
                    d.child(
                        item()
                            .id("sb-unsaved")
                            .debug_selector(|| "sb-unsaved".into())
                            .child(text("sb-unsaved", crate::i18n::t("● Unsaved").into()))
                            .text_color(c(p.text))
                            .when(labels, |d| d.child(crate::i18n::t("● Unsaved")))
                            .when(!labels, |d| d.child(div().size(px(6.)).rounded_full().bg(c(p.text))))
                            .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("● Unsaved").into())).into()),
                    )
                })
                .when(detail_width >= 720., |d| {
                    d.when(shown(StatusItem::Position), |d| d.child(
                        item()
                            .id("sb-position")
                            .relative()
                            .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Position), cx))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(p.surface_hover)))
                            .child(div().max_w(px(180.)).truncate().child(pos))
                            .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Go to Line/Column (⌃G)").into())).into())
                            .on_click(cx.listener(|this, _, window, cx| this.go_to_line(&GoToLine, window, cx))),
                    ))
                })
                .when(detail_width >= 1100., |d| {
                    d.when(shown(StatusItem::Indentation), |d| d.child(
                        item()
                            .id("sb-indent")
                            .relative()
                            .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Indent), cx))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(p.surface_hover)))
                            .child(indent)
                            .on_click(cx.listener(|this, _, window, cx| this.show_indent_picker(window, cx))),
                    ))
                    .when(shown(StatusItem::Encoding), |d| d.child(
                        item()
                            .id("sb-encoding")
                            .relative()
                            .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Encoding), cx))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(p.surface_hover)))
                            .child(encoding)
                            .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Reopen with Encoding…").into())).into())
                            .on_click(cx.listener(|this, _, window, cx| this.show_encoding_picker(false, window, cx))),
                    ))
                    .when(shown(StatusItem::LineEnding), |d| d.child(
                        item()
                            .id("sb-eol")
                            .relative()
                            .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::LineEnding), cx))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(p.surface_hover)))
                            .child(eol)
                            .on_click(cx.listener(|this, _, window, cx| this.show_eol_picker(window, cx))),
                    ))
                })
                .when(detail_width >= 900., |d| {
                    d.when(shown(StatusItem::Language), |d| d.child(
                        item()
                            .id("sb-language")
                            .relative()
                            .child(a11y::part_frame(a11y::Part::Status(a11y::StatusPart::Language), cx))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(p.surface_hover)))
                            .child(div().max_w(px(120.)).truncate().child(language))
                            .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Select Language Mode").into())).into())
                            .on_click(cx.listener(|this, _, window, cx| this.show_language_picker(window, cx))),
                    ))
                })
            })
    }

    /// The status bar's conflict count: the next merge conflict of the editor in front.
    fn next_conflict_from_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.active {
            self.activate(ix, window, cx);
        }
        if let Some(ed) = self.active_editor().cloned() {
            ed.update(cx, |e, cx| e.jump_conflict(true, cx));
        }
    }
}
