use crate::models::DenoiseFilter;
use crate::ui::theme::Palette;
use gpui_kit::*;

#[derive(Clone, Copy)]
pub(super) struct RecipeHelp {
    pub slot: usize,
    pub section: &'static str,
    pub button: &'static str,
    pub label: &'static str,
    pub body: &'static str,
}

pub(in crate::ui) const RECIPE_HELP_FOCUS_COUNT: usize = 12;

impl RecipeHelp {
    pub fn for_setting(title: &str) -> Option<Self> {
        let (slot, section, button, label, body) = match title {
            t if t.starts_with("Constant Quality (CRF") => (
                0, "format", "recipe-help-crf", "Which CRF number should I choose?",
                "Lower CRF keeps more detail and usually makes a larger file. Pick a representative clip and compare a few values with the same codec; HEVC and AV1 numbers are not directly comparable.",
            ),
            "Encoding Effort" => (
                1, "format", "recipe-help-effort", "What does Encoding Effort change?",
                "Slower presets give the encoder more time to find efficient choices. They can improve size or fidelity at a given CRF, but take longer; higher AV1 preset numbers are faster.",
            ),
            "Max Resolution" => (
                2, "processing", "recipe-help-resolution", "How does Max Resolution downsampling work?",
                "The limit applies to the shorter edge in landscape or portrait while preserving aspect ratio. Sources already below the limit are not enlarged; downsampling loses fine detail.",
            ),
            "Rotate / Flip" => (
                3, "processing", "recipe-help-transform", "How do Rotate and Flip work?",
                "Rotation and mirroring change the encoded pixels, not just a player tag. They apply when re-encoding, not when copying streams.",
            ),
            "HEVC Fine-Tuning" => (
                4, "processing", "recipe-help-tune", "What do HEVC Tune and AQ control?",
                "Tune selects codec decisions for particular content or playback needs. AQ changes where the encoder allocates bits within a frame. Leave both at their defaults if you do not have a specific problem to solve.",
            ),
            "Noise Reduction" => (
                5, "processing", "recipe-help-hevc-nr", "What does H.265 Noise Reduction do?",
                "libx265 can reduce noise inside the encoder. Off is 0, and larger values remove more noise but can soften hair and fabric. This is separate from the pre-encode video filter.",
            ),
            t if t.starts_with("Film Grain Synthesis") => (
                6, "processing", "recipe-help-fgs", "What does AV1 Film Grain Synthesis do?",
                "AV1 can describe grain separately and synthesize it during playback instead of spending bits storing the exact original grain. Stronger levels change the visible texture; try a comparison clip first.",
            ),
            "Pre-Encode Video Denoise" => (
                7, "processing", "recipe-help-denoise", "What does Pre-Encode Video Denoise do?", "",
            ),
            "10-bit Color Depth" => (
                8, "advanced", "recipe-help-ten-bit", "What does 10-bit Color Depth do?",
                "10-bit encode can reduce banding in smooth gradients, even for an 8-bit input, but does not restore detail or make the source HDR. Switch to 8-bit if an older player cannot decode Main 10.",
            ),
            "Tolerant Decode" => (
                9, "advanced", "recipe-help-tolerant", "What does Tolerant Decode do?",
                "Use for damaged inputs. FFmpeg can skip corrupt data instead of immediately aborting, so output can contain gaps. A long missing video section can still fail verification; inspect the result before using it.",
            ),
            "Custom FFmpeg Flags" => (
                10, "advanced", "recipe-help-flags", "How do custom FFmpeg output flags work?",
                "Extra output arguments go to FFmpeg for this recipe. A conflicting argument may override a planned setting or make the encode fail. Leave empty to use the regular controls only.",
            ),
            "Allow compatibility fallbacks" => (
                11, "advanced", "recipe-help-compat", "What do compatibility fallbacks allow?",
                "Without permission, unsupported streams can pause for review. Enabling fallbacks may select an angle, convert, or omit tracks where the corresponding policy allows it. It does not turn off safety checks.",
            ),
            _ => return None,
        };
        Some(Self { slot, section, button, label, body })
    }

    pub fn render(self) -> AnyElement {
        if self.button == "recipe-help-denoise" {
            return denoise_table().into_any_element();
        }
        div().flex_shrink_0().w_full().min_w_0().pb(px(8.)).pl(px(9.))
            .border_l_1().border_color(Palette::border())
            .text_xs().text_color(Palette::muted()).child(self.body).into_any_element()
    }
}

#[derive(serde::Deserialize)]
struct DenoiseOptionHelp {
    key: DenoiseFilter,
    label: String,
    #[cfg(test)]
    filter: Option<String>,
    #[serde(rename = "use")]
    when_to_use: String,
    tradeoff: String,
}

#[derive(serde::Deserialize)]
struct DenoiseHelp {
    note: String,
    options: Vec<DenoiseOptionHelp>,
}

fn denoise_help() -> &'static DenoiseHelp {
    static HELP: std::sync::OnceLock<DenoiseHelp> = std::sync::OnceLock::new();
    HELP.get_or_init(|| {
        serde_json::from_str(include_str!("../../../../../docs/ui/denoise-help.json"))
            .expect("valid bundled denoise comparison")
    })
}

fn denoise_table() -> Div {
    let help = denoise_help();
    let row = |id: SharedString, option: String, usage: &str, tradeoff: &str, header: bool| {
        let cell = |slot: &'static str, text: String, weight: FontWeight| {
            div().id(slot).min_w_0().font_weight(weight)
                .role(if header { Role::ColumnHeader } else if slot == "choice" { Role::RowHeader } else { Role::Cell })
                .aria_label(text.clone()).child(text)
        };
        div().id(id).role(Role::Row).flex().flex_shrink_0().w_full().min_w_0()
            .items_start().gap(px(10.)).px(px(4.)).py(px(6.))
            .border_b_1().border_color(Palette::border())
            .child(cell("choice", option, FontWeight::MEDIUM).w(relative(0.22)).flex_shrink_0())
            .child(cell("usage", usage.to_owned(), if header { FontWeight::MEDIUM } else { FontWeight::NORMAL }).flex_1())
            .child(cell("tradeoff", tradeoff.to_owned(), if header { FontWeight::MEDIUM } else { FontWeight::NORMAL }).flex_1())
    };
    div().debug_selector(|| "recipe-help-denoise-panel".to_owned())
        .flex().flex_col().flex_shrink_0().w_full().min_w_0().pb(px(6.))
        .text_xs().text_color(Palette::text())
        .child(div().id("recipe-denoise-comparison").role(Role::Table)
            .aria_label("Compare pre-encode denoise options")
            .flex().flex_col().w_full().min_w_0()
            .child(row("head".into(), "Option".into(), "What it does / When to use it", "Trade-off", true))
            .children(help.options.iter().enumerate().map(|(ix, choice)| {
                let mut label = choice.label.clone();
                if choice.key == DenoiseFilter::default() { label.push_str(" (default)"); }
                row(format!("denoise-{ix}").into(), label, &choice.when_to_use, &choice.tradeoff, false)
            })))
        .child(div().pt(px(6.)).text_color(Palette::muted()).child(help.note.clone()))
}

#[cfg(test)]
mod tests {
    use super::{denoise_help, DenoiseFilter};

    #[test]
    fn denoise_comparison_matches_planner_modes_and_default() {
        let help = denoise_help();
        assert_eq!(help.options.iter().map(|row| row.key).collect::<Vec<_>>(), [
            DenoiseFilter::default(), DenoiseFilter::Temporal,
            DenoiseFilter::ChromaSpeckles, DenoiseFilter::General,
        ]);
        for row in &help.options {
            assert_eq!(row.filter.as_deref(), row.key.ffmpeg_vf());
        }
    }
}
