use crate::backend_ext::decode_image_bytes_to_render_image;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{choice_pill, modal_btn, modal_btn_when};
use crate::ui::theme::Palette;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_shack_core::app_service::duplicate_frames::DuplicateFrameTarget as Target;
use media_shack_core::duplicates::{DuplicateGroup, DuplicateMember};
use std::sync::Arc;

struct Request {
    version: u64,
    targets: [Target; 2],
    time: f64,
}

pub(super) struct CatalogCompare {
    group_id: String,
    targets: Option<[Target; 2]>,
    time: Entity<InputState>,
    version: u64,
    pending: bool,
    reading: bool,
    queued: Option<Request>,
    frames: Option<[Arc<RenderImage>; 2]>,
    error: Option<String>,
}

fn visual(m: &DuplicateMember) -> bool {
    matches!(m.entry.media_type.as_str(), "video" | "image")
}

fn member<'a>(group: &'a DuplicateGroup, target: &Target) -> Option<&'a DuplicateMember> {
    group
        .members
        .iter()
        .find(|m| m.entry.file_key == target.file_key && visual(m))
}

fn select_side(pair: &mut [Target; 2], side: usize, target: Target) {
    if pair[1 - side].file_key == target.file_key {
        pair.swap(0, 1);
    } else {
        pair[side] = target;
    }
}

impl CatalogCompare {
    pub(super) fn new(window: &mut Window, cx: &mut Context<MediaShackApp>) -> Self {
        let time = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        cx.subscribe(&time, |app, _, event: &InputEvent, cx| {
            match event {
                InputEvent::Change => app.organize_ui.catalog_compare.invalidate(),
                InputEvent::PressEnter { .. } => app.compare_catalog_pair(cx),
                _ => return,
            }
            cx.notify();
        })
        .detach();
        Self {
            group_id: String::new(),
            targets: None,
            time,
            version: 0,
            pending: false,
            reading: false,
            queued: None,
            frames: None,
            error: None,
        }
    }

    fn invalidate(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.frames = None;
        self.error = None;
        self.queued = None;
        self.pending = false;
    }

    pub(super) fn close(&mut self) {
        self.invalidate();
        self.targets = None;
        self.group_id.clear();
    }

    pub(super) fn reconcile(&mut self, groups: &[DuplicateGroup]) {
        let Some(pair) = &self.targets else { return };
        if !groups.iter().any(|g| {
            g.group_id == self.group_id
                && pair.iter().all(|t| {
                    member(g, t).is_some_and(|m| {
                        m.entry.is_online && Target::for_member(g, m).as_ref() == Some(t)
                    })
                })
        }) {
            self.close();
        }
    }
}

impl MediaShackApp {
    fn compare_catalog_pair(&mut self, cx: &mut Context<Self>) {
        let org = &mut self.organize_ui;
        let view = &mut org.catalog_compare;
        if view.pending {
            return;
        }
        let Some(targets) = view.targets.clone() else {
            return;
        };
        let Some(group) = org
            .catalog_dup_groups
            .iter()
            .find(|g| g.group_id == view.group_id)
        else {
            return;
        };
        view.invalidate();
        let mut time = 0.0;
        for target in &targets {
            let Some(m) = member(group, target) else {
                view.close();
                return;
            };
            if !m.entry.is_online {
                view.error = Some("Reconnect the offline copy or select another.".into());
                cx.notify();
                return;
            }
            if m.entry.media_type == "video" {
                time = view
                    .time
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .unwrap_or(f64::NAN);
                if !time.is_finite()
                    || time < 0.0
                    || m.entry
                        .duration_secs
                        .is_some_and(|end| end > 0.0 && time >= end)
                {
                    view.error = Some("Choose a time in seconds within both clips.".into());
                    cx.notify();
                    return;
                }
            }
        }
        view.pending = true;
        let request = Request {
            version: view.version,
            targets,
            time,
        };
        if view.reading {
            view.queued = Some(request);
        } else {
            self.dispatch_catalog_pair(request, cx);
        }
        cx.notify();
    }

    // Bound a burst to one decoder and the latest distinct selection.
    fn dispatch_catalog_pair(&mut self, request: Request, cx: &mut Context<Self>) {
        self.organize_ui.catalog_compare.reading = true;
        let backend = self.backend.clone();
        let version = request.version;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let decode = |target: &Target| {
                        let bytes = backend.duplicate_comparison_frame(target, request.time)?;
                        decode_image_bytes_to_render_image(&bytes).ok_or_else(|| {
                            "Could not display this frame. Retry comparison.".to_string()
                        })
                    };
                    Ok::<_, String>([decode(&request.targets[0])?, decode(&request.targets[1])?])
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let view = &mut app.organize_ui.catalog_compare;
                view.reading = false;
                if version == view.version {
                    view.pending = false;
                    match result {
                        Ok(frames) => view.frames = Some(frames),
                        Err(e) => view.error = Some(e),
                    }
                }
                if let Some(next) = view.queued.take() {
                    app.dispatch_catalog_pair(next, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn duplicate_pair_buttons(
        &self,
        group: &DuplicateGroup,
        m: &DuplicateMember,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = &self.organize_ui.catalog_compare;
        if group.group_id != view.group_id || group.members.len() < 3 || !visual(m) {
            return None;
        }
        let pair = view.targets.as_ref()?;
        let target = Target::for_member(group, m)?;
        Some(
            div()
                .flex()
                .gap(px(4.0))
                .children(
                    ["Left", "Right"]
                        .into_iter()
                        .enumerate()
                        .map(|(side, label)| {
                            let target = target.clone();
                            choice_pill(
                                SharedString::from(format!("org-dups-pick-{index}-{side}")),
                                label,
                                pair[side].file_key == target.file_key,
                                cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    let view = &mut app.organize_ui.catalog_compare;
                                    if let Some(pair) = view.targets.as_mut() {
                                        if pair[side] != target {
                                            select_side(pair, side, target.clone());
                                            view.invalidate();
                                            cx.notify();
                                        }
                                    }
                                }),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn duplicate_comparison_controls(
        &self,
        group: &DuplicateGroup,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = &self.organize_ui.catalog_compare;
        let active = view.group_id == group.group_id;
        let pair = if active {
            view.targets.clone()?
        } else {
            let visuals = || group.members.iter().filter(|m| visual(m));
            let mut candidates = visuals()
                .filter(|m| m.entry.is_online)
                .chain(visuals().filter(|m| !m.entry.is_online));
            [
                Target::for_member(group, candidates.next()?)?,
                Target::for_member(group, candidates.next()?)?,
            ]
        };
        let members = [member(group, &pair[0])?, member(group, &pair[1])?];
        let video = members.iter().any(|m| m.entry.media_type == "video");
        let group_id = group.group_id.clone();
        let action = if active && view.error.is_some() {
            "Retry comparison"
        } else if video {
            "Compare Frames"
        } else {
            "Compare Images"
        };
        let bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.0))
            .when(active && video, |d| {
                d.child("Time (s)").child(
                    div()
                        .w(px(76.0))
                        .child(Input::new(&view.time).with_size(ComponentSize::XSmall)),
                )
            })
            .child(modal_btn_when(
                SharedString::from(format!("org-dups-open-{index}")),
                action,
                false,
                (active && view.pending).then_some("Loading comparison…"),
                cx.listener(move |app, _, _, cx| {
                    let view = &mut app.organize_ui.catalog_compare;
                    if view.group_id != group_id {
                        view.close();
                        view.group_id = group_id.clone();
                        view.targets = Some(pair.clone());
                    }
                    app.compare_catalog_pair(cx);
                }),
            ))
            .when(active, |d| {
                d.child(modal_btn(
                    "org-dups-compare-close",
                    "Close",
                    false,
                    cx.listener(|app, _, _, cx| {
                        app.organize_ui.catalog_compare.close();
                        cx.notify();
                    }),
                ))
            })
            .when(active && view.pending, |d| d.child("Loading frames…"));
        let mut panel = div().flex().flex_col().gap(px(6.0)).child(bar);
        if active {
            if let Some(error) = &view.error {
                panel = panel.child(div().text_color(Palette::text()).child(error.clone()));
            }
            panel = panel.child(div().flex().gap(px(6.0)).children(
                members.into_iter().enumerate().map(|(side, m)| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(div().truncate().child(format!(
                            "{}: {}",
                            if side == 0 { "Left" } else { "Right" },
                            m.entry.filename
                        )))
                        .when_some(view.frames.as_ref(), |d, frames| {
                            d.child(
                                img(frames[side].clone())
                                    .h(px(156.0))
                                    .w_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                }),
            ));
        }
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{select_side, Target};

    #[test]
    fn selecting_a_duplicate_side_swaps_instead_of_comparing_a_file_to_itself() {
        let target = |key: &str| Target {
            file_key: key.into(),
            location_id: key.into(),
            edge_id: "edge".into(),
            volume_id: "volume".into(),
            os_file_id: key.into(),
        };
        let mut pair = [target("one"), target("two")];
        select_side(&mut pair, 1, target("three"));
        assert_eq!(pair, [target("one"), target("three")]);
        select_side(&mut pair, 0, target("three"));
        assert_eq!(pair, [target("three"), target("one")]);
    }
}
