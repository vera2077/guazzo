//! Native Guazzo shell: eframe front end over the ported Rust engine.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icons_data;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use guazzo_core::adjust::{compile_adjust, default_adjust_spec};
use guazzo_core::autosave::{
    decode_autosave_snapshot_v2, encode_autosave_snapshot_v2, AutosaveScheduler,
    AutosaveSnapshotInput, AutosaveTabInput,
};
use guazzo_core::bgerase::{background_erase_dab, BgEraseOptions};
use guazzo_core::brushsettings::{
    brush_random, dab_variation, grain_texture, BrushControl, BrushSettings, DabBase, DabVariant,
    GrainKind,
};
use guazzo_core::colourreplace::{replace_colour_dab, ReplaceColourOptions};
use guazzo_core::docmeta::{builtin_presets, dimensions_to_pixels};
use guazzo_core::document::{Document, LayerId, LayerKind, LAYER_BLEND_MODES};
use guazzo_core::effects::{
    EffectBevel, EffectColour, EffectFill, EffectGlow, EffectGradient, EffectGradientStop,
    EffectShadow, EffectStroke, LayerEffects,
};
use guazzo_core::fillgradient::{default_fill_gradient, FillGradientSpec, FillGradientType};
use guazzo_core::fillpattern::{default_fill_pattern, FillPattern, FillPatternKind};
use guazzo_core::filter::{apply_filter, FilterKind, FilterOptions};
use guazzo_core::filter_stack::{normalize_recipe, MAX_FILTER_RECIPES};
use guazzo_core::filters2::{
    self, CloudMode, F2Rect, MinMaxMode, PolarMode, RadialMode, SpherizeMode,
};
use guazzo_core::flood::{
    erase_region, flood_fill, magic_wand, sample_grid, FloodOptions, RegionOptions, Rgba,
};
use guazzo_core::full_transform::{
    transform_grid_full, transform_layer_full, transform_selection, transform_smart_placement,
    FullTransformSpec, SmartPlacement, WarpSpec,
};
use guazzo_core::gradient::{fill_gradient, GradColor, GradientKind, GradientSpec, GradientStop};
use guazzo_core::heal::{spot_heal, FillOptions};
use guazzo_core::history::{
    capture_tiles, layer_add_command, snapshot_command, History, HistoryEntry, LayerSpot,
    SnapshotTarget, TileImages,
};
use guazzo_core::imageops::{flip, rotate180, rotate90, trim_bounds};
use guazzo_core::io::{deserialize_project, serialize_project};
use guazzo_core::jsmath::to_u8_clamped;
use guazzo_core::lookuptable::LookupTable;
use guazzo_core::magnetic::snap_to_edges;
use guazzo_core::mask::{clear_masked, PixelMask, Rect, SelectionMask};
use guazzo_core::mix::mix_colour;
use guazzo_core::paint::{stamp_dab, DabOptions, GrainSpec, Stretch, TipImage};
use guazzo_core::patch::patch_from_offset;
use guazzo_core::path::{flatten_path, pen_handle_for, PathAnchor};
use guazzo_core::perspective::{perspective_crop, quad_size, Quad};
use guazzo_core::polyselect::{polygon_mask, PolygonRule};
use guazzo_core::r#move::{apply_layer_move, snapshot_grid, GridSnapshot};
use guazzo_core::refine::{refine_selection, RefineOptions};
use guazzo_core::retouch::{
    clone_dab, dodge_burn_dab, focus_dab, red_eye_dab, sample_color, smudge_dab, sponge_dab,
    CloneOptions, DodgeBurnMode, DodgeBurnOptions, FocusMode, FocusOptions, RedEyeOptions,
    SmudgeOptions, SpongeMode, SpongeOptions, ToneRange,
};
use guazzo_core::selective::{
    default_selective, SelectiveMode, SelectiveSettings, SELECTIVE_RANGES,
};
use guazzo_core::selectops::{self, colour_range_selection, grow_selection, similar_selection};
use guazzo_core::shapes::{draw_shape, ShapeKind, ShapeSpec};
use guazzo_core::smart::{
    content_bounds, render_smart_into_grid, smart_source_from_grid, SmartRect, SmartSource,
};
use guazzo_format::codecs::{decode_image, encode_jpeg, encode_png, encode_webp_lossless};
use guazzo_format::psd::{document_to_psd_with_notes, psd_to_document};

mod text_tool;
use text_tool::{measure_text, rasterize_runs, rasterize_text, RasterText, RunStyle, TextAlign};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Brush,
    Eraser,
    Move,
    PatternStamp,
    ColourReplace,
    BgErase,
    Patch,
    Fill,
    Gradient,
    Shape,
    Perspective,
    Transform,
    RectSelect,
    EllipseSelect,
    Lasso,
    Pen,
    Wand,
    Text,
    Eyedropper,
    Clone,
    Heal,
    Crop,
    Dodge,
    Burn,
    Sponge,
    Blur,
    Sharpen,
    Smudge,
    RedEye,
    MagicErase,
    Quick,
    SelectionBrush,
    PolyLasso,
    Magnetic,
    Pencil,
    Mixer,
    Sampler,
    Count,
    Ruler,
    Note,
}

/// A grabbable part of the Free Transform overlay. `WarpPoint` carries the
/// row-major index into `FullTransformSpec::warp.offsets`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TransformHandle {
    Move,
    CornerTL,
    CornerTR,
    CornerBR,
    CornerBL,
    EdgeTop,
    EdgeRight,
    EdgeBottom,
    EdgeLeft,
    Rotate,
    Reference,
    WarpPoint(usize),
}

/// Named warp presets used by the options bar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WarpPreset {
    Bulge,
    Pinch,
    Wave,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterOp {
    Gaussian,
    Motion,
    RadialZoom,
    RadialSpin,
    Box,
    Sharpen,
    Unsharp,
    Noise,
    Median,
    Dust,
    Pinch,
    Spherize,
    Twirl,
    Ripple,
    Wave,
    Polar,
    FindEdges,
    Emboss,
    Solarize,
    Trace,
    Oil,
    Clouds,
    DifferenceClouds,
    LensFlare,
    Mosaic,
    Crystallize,
    HighPass,
    Offset,
    Minimum,
    Maximum,
}

struct FilterSpec {
    op: FilterOp,
    group: &'static str,
    label: &'static str,
    min: f32,
    max: f32,
    default: f32,
}

impl FilterOp {
    /// Stable ids shared with `FilterRecipe` and the project JSON.
    fn id(self) -> &'static str {
        match self {
            FilterOp::Gaussian => "gaussian",
            FilterOp::Motion => "motion",
            FilterOp::RadialZoom => "radial-zoom",
            FilterOp::RadialSpin => "radial-spin",
            FilterOp::Box => "box",
            FilterOp::Sharpen => "sharpen",
            FilterOp::Unsharp => "unsharp",
            FilterOp::Noise => "noise",
            FilterOp::Median => "median",
            FilterOp::Dust => "dust",
            FilterOp::Pinch => "pinch",
            FilterOp::Spherize => "spherize",
            FilterOp::Twirl => "twirl",
            FilterOp::Ripple => "ripple",
            FilterOp::Wave => "wave",
            FilterOp::Polar => "polar",
            FilterOp::FindEdges => "find-edges",
            FilterOp::Emboss => "emboss",
            FilterOp::Solarize => "solarize",
            FilterOp::Trace => "trace",
            FilterOp::Oil => "oil",
            FilterOp::Clouds => "clouds",
            FilterOp::DifferenceClouds => "difference-clouds",
            FilterOp::LensFlare => "lens-flare",
            FilterOp::Mosaic => "mosaic",
            FilterOp::Crystallize => "crystallize",
            FilterOp::HighPass => "high-pass",
            FilterOp::Offset => "offset",
            FilterOp::Minimum => "minimum",
            FilterOp::Maximum => "maximum",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        FILTER_SPECS.iter().find(|s| s.op.id() == id).map(|s| s.op)
    }
}

const FILTER_SPECS: &[FilterSpec] = &[
    FilterSpec {
        op: FilterOp::Gaussian,
        group: "Blur",
        label: "Gaussian Blur",
        min: 1.0,
        max: 25.0,
        default: 4.0,
    },
    FilterSpec {
        op: FilterOp::Motion,
        group: "Blur",
        label: "Motion Blur",
        min: 1.0,
        max: 60.0,
        default: 12.0,
    },
    FilterSpec {
        op: FilterOp::RadialZoom,
        group: "Blur",
        label: "Radial Blur (zoom)",
        min: 1.0,
        max: 100.0,
        default: 30.0,
    },
    FilterSpec {
        op: FilterOp::RadialSpin,
        group: "Blur",
        label: "Radial Blur (spin)",
        min: 1.0,
        max: 100.0,
        default: 20.0,
    },
    FilterSpec {
        op: FilterOp::Box,
        group: "Blur",
        label: "Box Blur",
        min: 1.0,
        max: 30.0,
        default: 5.0,
    },
    FilterSpec {
        op: FilterOp::Sharpen,
        group: "Sharpen",
        label: "Sharpen",
        min: 1.0,
        max: 100.0,
        default: 50.0,
    },
    FilterSpec {
        op: FilterOp::Unsharp,
        group: "Sharpen",
        label: "Unsharp Mask",
        min: 1.0,
        max: 100.0,
        default: 50.0,
    },
    FilterSpec {
        op: FilterOp::Noise,
        group: "Noise",
        label: "Add Noise",
        min: 1.0,
        max: 100.0,
        default: 25.0,
    },
    FilterSpec {
        op: FilterOp::Median,
        group: "Noise",
        label: "Median",
        min: 1.0,
        max: 6.0,
        default: 2.0,
    },
    FilterSpec {
        op: FilterOp::Dust,
        group: "Noise",
        label: "Dust & Scratches",
        min: 1.0,
        max: 5.0,
        default: 2.0,
    },
    FilterSpec {
        op: FilterOp::Pinch,
        group: "Distort",
        label: "Pinch",
        min: 1.0,
        max: 100.0,
        default: 40.0,
    },
    FilterSpec {
        op: FilterOp::Spherize,
        group: "Distort",
        label: "Spherize",
        min: 1.0,
        max: 100.0,
        default: 50.0,
    },
    FilterSpec {
        op: FilterOp::Twirl,
        group: "Distort",
        label: "Twirl",
        min: 1.0,
        max: 360.0,
        default: 120.0,
    },
    FilterSpec {
        op: FilterOp::Ripple,
        group: "Distort",
        label: "Ripple",
        min: 1.0,
        max: 40.0,
        default: 10.0,
    },
    FilterSpec {
        op: FilterOp::Wave,
        group: "Distort",
        label: "Wave",
        min: 1.0,
        max: 40.0,
        default: 10.0,
    },
    FilterSpec {
        op: FilterOp::Polar,
        group: "Distort",
        label: "Polar Coordinates",
        min: 0.0,
        max: 1.0,
        default: 0.0,
    },
    FilterSpec {
        op: FilterOp::FindEdges,
        group: "Stylize",
        label: "Find Edges",
        min: 0.0,
        max: 0.0,
        default: 0.0,
    },
    FilterSpec {
        op: FilterOp::Emboss,
        group: "Stylize",
        label: "Emboss",
        min: 30.0,
        max: 300.0,
        default: 135.0,
    },
    FilterSpec {
        op: FilterOp::Solarize,
        group: "Stylize",
        label: "Solarize",
        min: 1.0,
        max: 254.0,
        default: 128.0,
    },
    FilterSpec {
        op: FilterOp::Trace,
        group: "Stylize",
        label: "Trace Contour",
        min: 1.0,
        max: 254.0,
        default: 128.0,
    },
    FilterSpec {
        op: FilterOp::Oil,
        group: "Stylize",
        label: "Oil Paint",
        min: 1.0,
        max: 8.0,
        default: 4.0,
    },
    FilterSpec {
        op: FilterOp::Clouds,
        group: "Render",
        label: "Clouds",
        min: 1.0,
        max: 40.0,
        default: 8.0,
    },
    FilterSpec {
        op: FilterOp::DifferenceClouds,
        group: "Render",
        label: "Difference Clouds",
        min: 1.0,
        max: 40.0,
        default: 8.0,
    },
    FilterSpec {
        op: FilterOp::LensFlare,
        group: "Render",
        label: "Lens Flare",
        min: 10.0,
        max: 200.0,
        default: 100.0,
    },
    FilterSpec {
        op: FilterOp::Mosaic,
        group: "Pixelate",
        label: "Mosaic",
        min: 2.0,
        max: 64.0,
        default: 8.0,
    },
    FilterSpec {
        op: FilterOp::Crystallize,
        group: "Pixelate",
        label: "Crystallize",
        min: 3.0,
        max: 40.0,
        default: 10.0,
    },
    FilterSpec {
        op: FilterOp::HighPass,
        group: "Other",
        label: "High Pass",
        min: 1.0,
        max: 40.0,
        default: 10.0,
    },
    FilterSpec {
        op: FilterOp::Offset,
        group: "Other",
        label: "Offset",
        min: 1.0,
        max: 200.0,
        default: 40.0,
    },
    FilterSpec {
        op: FilterOp::Minimum,
        group: "Other",
        label: "Minimum",
        min: 1.0,
        max: 8.0,
        default: 2.0,
    },
    FilterSpec {
        op: FilterOp::Maximum,
        group: "Other",
        label: "Maximum",
        min: 1.0,
        max: 8.0,
        default: 2.0,
    },
];

impl FilterSpec {
    fn value_label(&self, value: f32) -> String {
        match self.op {
            FilterOp::Gaussian => format!("σ{value:.0}"),
            FilterOp::RadialZoom | FilterOp::RadialSpin => format!("{value:.0}"),
            FilterOp::Box
            | FilterOp::Motion
            | FilterOp::Median
            | FilterOp::Dust
            | FilterOp::Ripple
            | FilterOp::Wave
            | FilterOp::Oil
            | FilterOp::Mosaic
            | FilterOp::Crystallize
            | FilterOp::HighPass
            | FilterOp::Offset
            | FilterOp::Minimum
            | FilterOp::Maximum => {
                format!("{value:.0}px")
            }
            FilterOp::Sharpen => format!("{value:.0}"),
            FilterOp::Noise => format!("±{value:.0}"),
            FilterOp::Unsharp | FilterOp::Pinch | FilterOp::Spherize | FilterOp::LensFlare => {
                format!("{value:.0}%")
            }
            FilterOp::Twirl | FilterOp::Emboss => format!("{value:.0}°"),
            FilterOp::Solarize => format!(">{value:.0}"),
            FilterOp::Trace => format!("level {value:.0}"),
            FilterOp::Clouds | FilterOp::DifferenceClouds => format!("seed {value:.0}"),
            FilterOp::Polar => {
                if value < 0.5 {
                    "rect → polar".into()
                } else {
                    "polar → rect".into()
                }
            }
            FilterOp::FindEdges => String::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct FilterDialog {
    spec: usize,
    amount: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FillLayerKind {
    Solid,
    Gradient,
    Pattern,
}

#[derive(Clone, Debug)]
struct FillLayerDialog {
    open: bool,
    kind: FillLayerKind,
    color: [u8; 3],
    gradient: FillGradientSpec,
    pattern: FillPattern,
}

impl FillLayerDialog {
    fn blank(color: [u8; 3], pattern: FillPattern) -> Self {
        Self {
            open: false,
            kind: FillLayerKind::Solid,
            color,
            gradient: default_fill_gradient(),
            pattern,
        }
    }

    /// Recipes for the chosen kind. Only one of gradient/pattern is ever set,
    /// matching what Document::add_fill_layer expects.
    fn recipe(
        &self,
    ) -> (
        [u8; 3],
        Option<serde_json::Value>,
        Option<serde_json::Value>,
        &'static str,
    ) {
        match self.kind {
            FillLayerKind::Solid => (self.color, None, None, "Solid Fill"),
            FillLayerKind::Gradient => (
                self.color,
                serde_json::to_value(&self.gradient).ok(),
                None,
                "Gradient Fill",
            ),
            FillLayerKind::Pattern => (
                self.color,
                None,
                serde_json::to_value(&self.pattern).ok(),
                "Pattern Fill",
            ),
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct HistogramStats {
    luma: [u32; 32],
    red: [u32; 32],
    green: [u32; 32],
    blue: [u32; 32],
    clipped_black: u32,
    clipped_white: u32,
}

/// One pass over a composite: luma and per-channel bins plus true black/white
/// clipping counts. Pure so the histogram can be tested without an egui frame.
fn sample_histogram(rgba: &[u8]) -> HistogramStats {
    let mut stats = HistogramStats::default();
    let stride = (rgba.len() / 8192).max(4);
    for px in rgba.chunks_exact(4).step_by(stride) {
        let r = px[0] as u32;
        let g = px[1] as u32;
        let b = px[2] as u32;
        let lum = (r * 54 + g * 183 + b * 19) / 256;
        stats.luma[(lum / 8) as usize] += 1;
        stats.red[(r / 8) as usize] += 1;
        stats.green[(g / 8) as usize] += 1;
        stats.blue[(b / 8) as usize] += 1;
        if r == 0 && g == 0 && b == 0 {
            stats.clipped_black += 1;
        }
        if r == 255 && g == 255 && b == 255 {
            stats.clipped_white += 1;
        }
    }
    stats
}

/// The same fit/zoom/pan mapping as the canvas painter, usable from the right
/// dock (which is laid out before the canvas). None means off-canvas.
fn pointer_to_doc(
    hover: Option<egui::Pos2>,
    bounds: egui::Rect,
    zoom: f32,
    pan: egui::Vec2,
    doc_w: i64,
    doc_h: i64,
) -> Option<(f32, f32)> {
    let pos = hover?;
    let (dw, dh) = (doc_w as f32, doc_h as f32);
    if dw <= 0.0 || dh <= 0.0 {
        return None;
    }
    let fit = ((bounds.width() - 32.0) / dw)
        .min((bounds.height() - 32.0) / dh)
        .clamp(0.01, 8.0);
    let scale = (fit * zoom).clamp(0.005, 32.0);
    let size = egui::vec2(dw * scale, dh * scale);
    let canvas = egui::Rect::from_center_size(bounds.center() + pan, size);
    if !canvas.contains(pos) {
        return None;
    }
    Some((
        (pos.x - canvas.min.x) / scale,
        (pos.y - canvas.min.y) / scale,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AdjustKind {
    BrightnessContrast,
    Levels,
    Curves,
    Exposure,
    Vibrance,
    HueSat,
    ColorBalance,
    BlackWhite,
    PhotoFilter,
    Invert,
    Posterize,
    Threshold,
    Desaturate,
    GradientMap,
    ChannelMixer,
    SelectiveColour,
    ColorLookup,
}

struct AdjustUi {
    open: bool,
    kind: AdjustKind,
    brightness: f32,
    contrast: f32,
    in_black: f32,
    in_white: f32,
    gamma: f32,
    curve: [f32; 5],
    exposure: f32,
    vibrance: f32,
    hue: f32,
    saturation: f32,
    lightness: f32,
    balance: [[f32; 3]; 3],
    preserve_balance: bool,
    bw_weights: [f32; 6],
    bw_tint_on: bool,
    bw_tint: [u8; 3],
    pf_color: [u8; 3],
    pf_density: f32,
    pf_preserve: bool,
    posterize: f32,
    threshold: f32,
    grad_colors: [[u8; 3]; 3],
    mixer: [[f32; 3]; 3],
    mixer_constant: [f32; 3],
    monochrome: bool,
    gray_mix: [f32; 3],
    selective: SelectiveSettings,
    sel_range: usize,
    lut: Option<LookupTable>,
}

impl AdjustUi {
    fn blank(kind: AdjustKind) -> Self {
        Self {
            open: false,
            kind,
            brightness: 0.0,
            contrast: 0.0,
            in_black: 0.0,
            in_white: 255.0,
            gamma: 1.0,
            curve: [0.0, 64.0, 128.0, 192.0, 255.0],
            exposure: 0.0,
            vibrance: 0.0,
            hue: 0.0,
            saturation: 0.0,
            lightness: 0.0,
            balance: [[0.0; 3]; 3],
            preserve_balance: true,
            bw_weights: [40.0, 20.0, 60.0, 60.0, 40.0, 40.0],
            bw_tint_on: false,
            bw_tint: [220, 180, 120],
            pf_color: [236, 138, 0],
            pf_density: 25.0,
            pf_preserve: true,
            posterize: 4.0,
            threshold: 128.0,
            grad_colors: [[0, 0, 0], [128, 128, 128], [255, 255, 255]],
            mixer: [[100.0, 0.0, 0.0], [0.0, 100.0, 0.0], [0.0, 0.0, 100.0]],
            mixer_constant: [0.0; 3],
            monochrome: false,
            gray_mix: [30.0, 59.0, 11.0],
            selective: default_selective(),
            sel_range: 0,
            lut: None,
        }
    }
}

impl AdjustKind {
    const ALL: [AdjustKind; 17] = [
        AdjustKind::BrightnessContrast,
        AdjustKind::Levels,
        AdjustKind::Curves,
        AdjustKind::Exposure,
        AdjustKind::Vibrance,
        AdjustKind::HueSat,
        AdjustKind::ColorBalance,
        AdjustKind::BlackWhite,
        AdjustKind::PhotoFilter,
        AdjustKind::Invert,
        AdjustKind::Posterize,
        AdjustKind::Threshold,
        AdjustKind::Desaturate,
        AdjustKind::GradientMap,
        AdjustKind::ChannelMixer,
        AdjustKind::SelectiveColour,
        AdjustKind::ColorLookup,
    ];

    fn id(self) -> &'static str {
        match self {
            AdjustKind::BrightnessContrast => "brightness-contrast",
            AdjustKind::Levels => "levels",
            AdjustKind::Curves => "curves",
            AdjustKind::Exposure => "exposure",
            AdjustKind::Vibrance => "vibrance",
            AdjustKind::HueSat => "hue-sat",
            AdjustKind::ColorBalance => "color-balance",
            AdjustKind::BlackWhite => "black-white",
            AdjustKind::PhotoFilter => "photo-filter",
            AdjustKind::Invert => "invert",
            AdjustKind::Posterize => "posterize",
            AdjustKind::Threshold => "threshold",
            AdjustKind::Desaturate => "desaturate",
            AdjustKind::GradientMap => "gradient-map",
            AdjustKind::ChannelMixer => "channel-mixer",
            AdjustKind::SelectiveColour => "selective-colour",
            AdjustKind::ColorLookup => "color-lookup",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    fn label(self) -> &'static str {
        match self {
            AdjustKind::BrightnessContrast => "Brightness / Contrast",
            AdjustKind::Levels => "Levels",
            AdjustKind::Curves => "Curves",
            AdjustKind::Exposure => "Exposure",
            AdjustKind::Vibrance => "Vibrance",
            AdjustKind::HueSat => "Hue / Saturation",
            AdjustKind::ColorBalance => "Colour Balance",
            AdjustKind::BlackWhite => "Black & White",
            AdjustKind::PhotoFilter => "Photo Filter",
            AdjustKind::Invert => "Invert",
            AdjustKind::Posterize => "Posterize",
            AdjustKind::Threshold => "Threshold",
            AdjustKind::Desaturate => "Desaturate",
            AdjustKind::GradientMap => "Gradient Map",
            AdjustKind::ChannelMixer => "Channel Mixer",
            AdjustKind::SelectiveColour => "Selective Colour",
            AdjustKind::ColorLookup => "Colour Lookup",
        }
    }
}

fn adjustment_spec(a: &AdjustUi) -> serde_json::Value {
    match a.kind {
        AdjustKind::BrightnessContrast => serde_json::json!({
            "kind": "brightness-contrast", "brightness": a.brightness, "contrast": a.contrast,
        }),
        AdjustKind::Levels => serde_json::json!({
            "kind": "levels",
            "levels": {"inBlack": a.in_black, "inWhite": a.in_white, "gamma": a.gamma,
                       "outBlack": 0, "outWhite": 255},
        }),
        AdjustKind::Curves => serde_json::json!({
            "kind": "curves",
            "curves": {"rgb": [
                {"x": 0, "y": a.curve[0]}, {"x": 64, "y": a.curve[1]},
                {"x": 128, "y": a.curve[2]}, {"x": 192, "y": a.curve[3]},
                {"x": 255, "y": a.curve[4]},
            ]},
        }),
        AdjustKind::Exposure => serde_json::json!({"kind": "exposure", "stops": a.exposure}),
        AdjustKind::Vibrance => serde_json::json!({"kind": "vibrance", "amount": a.vibrance}),
        AdjustKind::HueSat => serde_json::json!({
            "kind": "hue-sat", "hue": a.hue, "saturation": a.saturation,
            "lightness": a.lightness,
        }),
        AdjustKind::ColorBalance => serde_json::json!({
            "kind": "color-balance",
            "colorBalance": {
                "shadows": {"r": a.balance[0][0], "g": a.balance[0][1], "b": a.balance[0][2]},
                "midtones": {"r": a.balance[1][0], "g": a.balance[1][1], "b": a.balance[1][2]},
                "highlights": {"r": a.balance[2][0], "g": a.balance[2][1], "b": a.balance[2][2]},
                "preserveLuminosity": a.preserve_balance,
            },
        }),
        AdjustKind::BlackWhite => {
            let mut v = serde_json::json!({
                "kind": "black-white",
                "blackWhite": {
                    "r": a.bw_weights[0], "y": a.bw_weights[1], "g": a.bw_weights[2],
                    "c": a.bw_weights[3], "b": a.bw_weights[4], "m": a.bw_weights[5],
                },
            });
            if a.bw_tint_on {
                v["blackWhiteTint"] = serde_json::json!(a.bw_tint);
            }
            v
        }
        AdjustKind::PhotoFilter => serde_json::json!({
            "kind": "photo-filter",
            "photoFilter": {"color": a.pf_color, "density": a.pf_density,
                            "preserveLuminosity": a.pf_preserve},
        }),
        AdjustKind::Invert => serde_json::json!({"kind": "invert"}),
        AdjustKind::Posterize => {
            serde_json::json!({"kind": "posterize", "posterizeLevels": a.posterize})
        }
        AdjustKind::Threshold => {
            serde_json::json!({"kind": "threshold", "thresholdLevel": a.threshold})
        }
        AdjustKind::Desaturate => serde_json::json!({"kind": "desaturate"}),
        AdjustKind::GradientMap => serde_json::json!({
            "kind": "gradient-map",
            "map": [
                {"pos": 0.0, "color": a.grad_colors[0]},
                {"pos": 0.5, "color": a.grad_colors[1]},
                {"pos": 1.0, "color": a.grad_colors[2]},
            ],
        }),
        AdjustKind::ChannelMixer => {
            let mut v = serde_json::json!({
                "kind": "channel-mixer",
                "mixer": {
                    "red": {"r": a.mixer[0][0], "g": a.mixer[0][1], "b": a.mixer[0][2],
                            "constant": a.mixer_constant[0]},
                    "green": {"r": a.mixer[1][0], "g": a.mixer[1][1], "b": a.mixer[1][2],
                              "constant": a.mixer_constant[1]},
                    "blue": {"r": a.mixer[2][0], "g": a.mixer[2][1], "b": a.mixer[2][2],
                             "constant": a.mixer_constant[2]},
                },
            });
            if a.monochrome {
                v["mixer"]["gray"] = serde_json::json!({
                    "r": a.gray_mix[0], "g": a.gray_mix[1], "b": a.gray_mix[2], "constant": 0,
                });
            }
            v
        }
        AdjustKind::SelectiveColour => serde_json::json!({
            "kind": "selective-colour", "selective": a.selective,
        }),
        AdjustKind::ColorLookup => match &a.lut {
            Some(t) => serde_json::json!({"kind": "color-lookup", "lookup": t}),
            None => serde_json::json!({"kind": "color-lookup"}),
        },
    }
}

/// Which part of a canvas text box a drag grabbed. Corners are named in the
/// box's own unrotated space so hit-testing can inverse-rotate the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextDragKind {
    Move,
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
    Rotate,
}

/// Base text style as the toolbar shows it, snapshotted when a session opens.
#[derive(Clone, PartialEq)]
struct TextBaseStyle {
    size: f32,
    color: [u8; 3],
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    align: TextAlign,
    font: String,
}

/// Everything that changes the rotated live preview's pixels. Angle is part of
/// the key even though it only affects the mesh, so a rotation drag refreshes
/// the preview instead of leaving a stale frame behind.
type RotationPreviewKey = (
    String,
    f32,
    [u8; 3],
    TextAlign,
    String,
    Option<f32>,
    bool,
    bool,
    bool,
    bool,
    f32,
);

/// Box geometry as it was committed, so a commit that changes nothing can be
/// recognised and skipped instead of pushing an empty undo entry.
#[derive(Clone, Copy, PartialEq)]
struct TextGeometry {
    x: f32,
    y: f32,
    w: f32,
    angle: f32,
}

/// The single live canvas text editor.
///
/// The transparent `egui::TextEdit` overlay owns typing, caret, selection,
/// clipboard and IME; this struct owns the box, the base style and the original
/// recipe so a commit can write the runs back without flattening them. Nothing
/// else in the app may edit text while this session is live.
#[derive(Clone)]
struct TextSession {
    /// `None` for a new layer until the first commit creates it.
    layer: Option<LayerId>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    angle: f32,
    /// Plain editable text; one `\n` separates recipe lines.
    text: String,
    size: f32,
    color: [u8; 3],
    align: TextAlign,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    font: String,
    /// `Some(w)` for paragraph text (wrap width), `None` for point text.
    wrap: Option<f32>,
    /// Recipe lines captured when the session opened. Written back untouched
    /// when the text is committed unchanged, so multi-run styling survives.
    original_lines: Option<serde_json::Value>,
    original_text: String,
    original_style: TextBaseStyle,
    original_geometry: TextGeometry,
    drag: Option<TextDragKind>,
    focus_requested: bool,
    /// Whether the overlay had keyboard focus on the previous frame. egui
    /// clears a text edit's focus on Escape before the frame runs (its default
    /// EventFilter does not claim Escape), so the Escape frame must consult
    /// this instead of the live focus state.
    had_focus: bool,
    /// Screen rect of the overlay last frame, for click-outside commits.
    overlay_rect: Option<egui::Rect>,
}
#[derive(Clone)]
struct TextDraft {
    open: bool,
    content: String,
    size: f32,
    color: [u8; 3],
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    font: String,
    align: TextAlign,
    x: f64,
    y: f64,
    wrap: Option<f32>,
    editing: Option<LayerId>,
    /// Recipe lines captured when editing started, so applying an untouched
    /// multi-run layer does not flatten its runs.
    original_lines: Option<serde_json::Value>,
    original_content: String,
}

#[derive(Clone)]
struct TextRunRow {
    text: String,
    size: f32,
    color: [u8; 3],
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    font: String,
}

#[derive(Clone)]
struct TextRunsDraft {
    open: bool,
    layer: Option<LayerId>,
    lines: Vec<Vec<TextRunRow>>,
    base_size: f32,
    base_color: [u8; 3],
    align: TextAlign,
    wrap: Option<f32>,
    x: f64,
    y: f64,
    restyle_line: usize,
    restyle_from: usize,
    restyle_to: usize,
    restyle_bold: bool,
}

impl Default for TextRunsDraft {
    fn default() -> Self {
        Self {
            open: false,
            layer: None,
            lines: Vec::new(),
            base_size: 48.0,
            base_color: [20, 20, 20],
            align: TextAlign::Left,
            wrap: None,
            x: 0.0,
            y: 0.0,
            restyle_line: 0,
            restyle_from: 0,
            restyle_to: 0,
            restyle_bold: true,
        }
    }
}

#[derive(Clone)]
struct NotePin {
    x: f32,
    y: f32,
    text: String,
}

struct TabState {
    doc: Document,
    active: LayerId,
    history: History,
    file: Option<PathBuf>,
    name: String,
    mask_edit: bool,
    stroke_before: Option<TileImages>,
    text: TextDraft,
    zoom: f32,
    pan: egui::Vec2,
    samples: Vec<[u8; 3]>,
    count_marks: Vec<(f32, f32)>,
    ruler: Option<((f32, f32), (f32, f32))>,
    notes: Vec<NotePin>,
}

#[derive(Clone)]
struct OverviewCard {
    name: String,
    texture: egui::TextureHandle,
    size: egui::Vec2,
}

#[derive(Clone)]
struct ClipImage {
    data: Vec<u8>,
    w: i64,
    h: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectModify {
    Expand,
    Contract,
    Feather,
    Smooth,
    Border,
    Grow,
    Similar,
    ColorRange,
    Refine,
}

impl SelectModify {
    fn label(self) -> &'static str {
        match self {
            Self::Expand => "Expand Selection",
            Self::Contract => "Contract Selection",
            Self::Feather => "Feather Selection",
            Self::Smooth => "Smooth Selection",
            Self::Border => "Border Selection",
            Self::Grow => "Grow Selection",
            Self::Similar => "Similar Selection",
            Self::ColorRange => "Colour Range",
            Self::Refine => "Refine Selection",
        }
    }

    fn default_amount(self) -> f32 {
        match self {
            Self::Feather | Self::Refine => 5.0,
            Self::Smooth => 3.0,
            Self::Grow | Self::Similar => 32.0,
            _ => 4.0,
        }
    }
}

#[derive(Clone, Copy)]
struct SelectUi {
    open: bool,
    action: SelectModify,
    amount: f32,
    tolerance: f32,
    colour: [u8; 3],
    feather: f32,
    out_below: f32,
    in_above: f32,
}

impl Default for SelectUi {
    fn default() -> Self {
        Self {
            open: false,
            action: SelectModify::Expand,
            amount: 4.0,
            tolerance: 32.0,
            colour: [128, 128, 128],
            feather: 0.0,
            out_below: 26.0,
            in_above: 229.0,
        }
    }
}

/// Marquee family shape: a normal box, or Photoshop's one-pixel strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarqueeShape {
    Rect,
    Row,
    Column,
}

impl MarqueeShape {
    const ALL: [Self; 3] = [Self::Rect, Self::Row, Self::Column];
    fn label(self) -> &'static str {
        match self {
            Self::Rect => "Rectangle",
            Self::Row => "Single Row",
            Self::Column => "Single Column",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrushTipKind {
    Round,
    Chalk,
    Spray,
    Square,
}

impl BrushTipKind {
    const ALL: [Self; 4] = [Self::Round, Self::Chalk, Self::Spray, Self::Square];
    fn label(self) -> &'static str {
        match self {
            Self::Round => "Round",
            Self::Chalk => "Chalk",
            Self::Spray => "Spray",
            Self::Square => "Square",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DualTipKind {
    None,
    Chalk,
    Spray,
    Square,
}

impl DualTipKind {
    const ALL: [Self; 4] = [Self::None, Self::Chalk, Self::Spray, Self::Square];
    fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Chalk => "Chalk",
            Self::Spray => "Spray",
            Self::Square => "Square",
        }
    }
}

/// One reorderable panel in the right dock. The order lives in
/// GuazzoApp::panel_order; the label and default open state are per kind so
/// a reordered dock keeps the same widget ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PanelKind {
    Layers,
    History,
    Histogram,
    Info,
    Adjustments,
    Tonal,
    Filters,
    Colour,
    Brush,
}

impl PanelKind {
    fn label(self) -> &'static str {
        match self {
            Self::Layers => "Layers",
            Self::History => "History",
            Self::Histogram => "Histogram",
            Self::Info => "Info",
            Self::Adjustments => "Adjustments",
            Self::Tonal => "Tonal",
            Self::Filters => "Filters",
            Self::Colour => "Colour",
            Self::Brush => "Brush",
        }
    }

    /// The historical dock: these panels were open by default.
    fn default_open(self) -> bool {
        matches!(
            self,
            Self::Layers | Self::History | Self::Histogram | Self::Info | Self::Colour
        )
    }
}

/// The dock order a fresh session starts with.
fn default_panel_order() -> Vec<PanelKind> {
    vec![
        PanelKind::Layers,
        PanelKind::History,
        PanelKind::Histogram,
        PanelKind::Info,
        PanelKind::Adjustments,
        PanelKind::Tonal,
        PanelKind::Filters,
        PanelKind::Colour,
        PanelKind::Brush,
    ]
}

/// Move the dragged panel to insert_at, an index in the list without it.
/// Returns whether the order actually changed.
fn move_panel_to(order: &mut Vec<PanelKind>, dragged: PanelKind, insert_at: usize) -> bool {
    let Some(from) = order.iter().position(|k| *k == dragged) else {
        return false;
    };
    order.remove(from);
    let at = insert_at.min(order.len());
    order.insert(at, dragged);
    from != at
}

/// Shell-local: core FocusMode models only Blur/Sharpen; the HTML focus tool
/// also offers Smudge, which this app routes to smudge_dab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusModeChoice {
    Blur,
    Sharpen,
    Smudge,
}

impl FocusModeChoice {
    const ALL: [Self; 3] = [Self::Blur, Self::Sharpen, Self::Smudge];
    fn label(self) -> &'static str {
        match self {
            Self::Blur => "Blur",
            Self::Sharpen => "Sharpen",
            Self::Smudge => "Smudge",
        }
    }
}

static CHALK_TIP: OnceLock<TipImage> = OnceLock::new();
static SPRAY_TIP: OnceLock<TipImage> = OnceLock::new();
static SQUARE_TIP: OnceLock<TipImage> = OnceLock::new();

fn chalk_tip() -> &'static TipImage {
    CHALK_TIP.get_or_init(|| {
        const SIZE: usize = 64;
        let c = (SIZE - 1) as f64 / 2.0;
        let mut rnd = brush_random(0x9e37_79b9);
        let mut data = vec![0u8; SIZE * SIZE * 4];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let d = ((x as f64 - c).hypot(y as f64 - c) / c).min(1.0);
                if d > 1.0 {
                    continue;
                }
                let mut a = (1.0 - d * d) * 255.0 * (0.55 + 0.45 * rnd());
                if rnd() < 0.22 {
                    a = 0.0;
                }
                data[(y * SIZE + x) * 4 + 3] = a.round().clamp(0.0, 255.0) as u8;
            }
        }
        TipImage::new(data, SIZE, SIZE)
    })
}

fn spray_tip() -> &'static TipImage {
    SPRAY_TIP.get_or_init(|| {
        const SIZE: usize = 64;
        let mut rnd = brush_random(0x1234_abcd);
        let mut data = vec![0u8; SIZE * SIZE * 4];
        for _ in 0..1100 {
            let ang = rnd() * std::f64::consts::TAU;
            let rad = rnd().sqrt() * (SIZE as f64 / 2.0 - 2.0);
            let cx = (SIZE as f64 / 2.0 + ang.cos() * rad).round() as i64;
            let cy = (SIZE as f64 / 2.0 + ang.sin() * rad).round() as i64;
            let r = if rnd() < 0.3 { 2 } else { 1 };
            for dy in -r..=r {
                for dx in -r..=r {
                    let (gx, gy) = (cx + dx, cy + dy);
                    if gx < 0 || gy < 0 || gx >= SIZE as i64 || gy >= SIZE as i64 {
                        continue;
                    }
                    let i = (gy as usize * SIZE + gx as usize) * 4 + 3;
                    data[i] = data[i].max(200);
                }
            }
        }
        TipImage::new(data, SIZE, SIZE)
    })
}

fn square_tip() -> &'static TipImage {
    SQUARE_TIP.get_or_init(|| TipImage::new(vec![255u8; 32 * 32 * 4], 32, 32))
}

fn tip_for(kind: BrushTipKind) -> Option<&'static TipImage> {
    match kind {
        BrushTipKind::Round => None,
        BrushTipKind::Chalk => Some(chalk_tip()),
        BrushTipKind::Spray => Some(spray_tip()),
        BrushTipKind::Square => Some(square_tip()),
    }
}

fn dual_tip_for(kind: DualTipKind) -> Option<&'static TipImage> {
    match kind {
        DualTipKind::None => None,
        DualTipKind::Chalk => Some(chalk_tip()),
        DualTipKind::Spray => Some(spray_tip()),
        DualTipKind::Square => Some(square_tip()),
    }
}

fn brush_control_label(value: BrushControl) -> &'static str {
    match value {
        BrushControl::Off => "Off",
        BrushControl::Pressure => "Pressure",
        BrushControl::Tilt => "Tilt",
    }
}

fn brush_control_row(ui: &mut egui::Ui, id: &str, label: &str, value: &mut BrushControl) {
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(id)
            .selected_text(brush_control_label(*value))
            .show_ui(ui, |ui| {
                for control in [
                    BrushControl::Off,
                    BrushControl::Pressure,
                    BrushControl::Tilt,
                ] {
                    ui.selectable_value(value, control, brush_control_label(control));
                }
            });
    });
}

fn grain_label(kind: GrainKind) -> &'static str {
    match kind {
        GrainKind::Fine => "Fine",
        GrainKind::Coarse => "Coarse",
        GrainKind::Chalk => "Chalk",
    }
}

type BrushPreviewKey = (
    BrushSettings,
    BrushTipKind,
    DualTipKind,
    [u8; 3],
    [u8; 3],
    f32,
    f32,
);

struct GuazzoApp {
    /// The one live canvas text editor; `None` when nothing is being typed.
    text_session: Option<TextSession>,
    /// Press origin (document space) of a Text-tool drag, so a click makes
    /// point text and a drag makes a paragraph box with a wrap width.
    text_press: Option<(f32, f32)>,
    /// Caret field ids drawn this frame. Focus is evaluated against last
    /// frame's ids, so a focused text field always gates shortcuts without
    /// the sticky-focus trap of asking egui whether *any* widget has focus.
    text_fields_now: std::collections::HashSet<egui::Id>,
    text_fields_last: std::collections::HashSet<egui::Id>,
    /// Who owned the keyboard at the end of the previous frame. egui clears
    /// focus in begin_pass on Escape, so this is the only way to tell an
    /// Escape from the canvas overlay from an Escape in another field.
    last_focused_id: Option<egui::Id>,
    /// Text families already handed to egui, so the live overlay lays text out
    /// with the same face the commit rasterizes.
    registered_text_fonts: std::collections::HashSet<String>,
    /// Cached live preview for a rotated session, keyed by the recipe fields
    /// that change its pixels (angle included, see rotation_preview_key).
    rot_preview_key: Option<RotationPreviewKey>,
    rot_preview_tex: Option<egui::TextureHandle>,
    rot_preview_size: (usize, usize),
    doc: Document,
    active: LayerId,
    tool: Tool,
    rail_compact: bool,
    layers_height: f32,
    toolbar_page: usize,
    brush_size: f32,
    brush_hardness: f32,
    brush_opacity: f32,
    brush_flow: f32,
    brush_scatter: f32,
    brush_count: f32,
    brush_tip: BrushTipKind,
    brush_smooth: f32,
    brush_airbrush: bool,
    brush_pressure: bool,
    brush_dual_tip: DualTipKind,
    brush_dual_scale: f32,
    /// Full Photoshop-style brush recipe. The toolbar sliders mirror the
    /// fields that have canonical bar controls (see `resolved_brush_settings`).
    brush_settings: BrushSettings,
    /// Right-dock panel order; dragging a header handle reorders this.
    panel_order: Vec<PanelKind>,
    panel_drag: Option<PanelKind>,
    panel_hover: Option<PanelKind>,
    /// The floating Brush Settings window.
    brush_settings_open: bool,
    brush_preview_key: Option<BrushPreviewKey>,
    brush_preview_tex: Option<egui::TextureHandle>,
    stylus_pressure: f32,
    brush_smooth_pos: Option<(f32, f32)>,
    brush_smooth_target: Option<(f32, f32)>,
    airbrush_pos: Option<(f32, f32)>,
    airbrush_tick: Option<Instant>,
    retouch_amount: f32,
    tone_range: ToneRange,
    contiguous: bool,
    clone_aligned: bool,
    clone_offset: Option<(i64, i64)>,
    marquee_shape: MarqueeShape,
    pen_freeform: bool,
    ff_points: Vec<[f64; 2]>,
    dodge_mode: DodgeBurnMode,
    burn_mode: DodgeBurnMode,
    sponge_mode: SpongeMode,
    blur_mode: FocusModeChoice,
    sharpen_mode: FocusModeChoice,
    smudge_mode: FocusModeChoice,
    clone_anchor: Option<(f32, f32)>,
    quick_tolerance: f32,
    quick_last: Option<(f32, f32)>,
    poly_points: Vec<[f64; 2]>,
    poly_cursor: Option<(f32, f32)>,
    magnetic_points: Vec<[f64; 2]>,
    magnetic_radius: f32,
    mixer_wet: f32,
    eyedropper_size: i64,
    samples: Vec<[u8; 3]>,
    count_marks: Vec<(f32, f32)>,
    ruler: Option<((f32, f32), (f32, f32))>,
    notes: Vec<NotePin>,
    note_open: Option<usize>,
    note_draft: String,
    move_start: Option<(f32, f32)>,
    move_snapshot: Option<GridSnapshot>,
    move_changed: bool,
    pattern: FillPattern,
    pattern_scale: f32,
    replace_target: Option<[u8; 3]>,
    replace_tolerance: f32,
    bg_target: Option<[u8; 3]>,
    bg_tolerance: f32,
    patch_start: Option<(f32, f32)>,
    color: [u8; 3],
    color2: [u8; 3],
    gradient_from: Option<(f32, f32)>,
    gradient_to: Option<(f32, f32)>,
    gradient_radial: bool,
    gradient_from_alpha: f32,
    gradient_to_alpha: f32,
    gradient_angle: f32,
    shape_kind: ShapeKind,
    shape_sides: f32,
    shape_radius: f32,
    shape_stroke_width: f32,
    shape_drag: Option<(f32, f32)>,
    shape_to: Option<(f32, f32)>,
    persp_quad: Option<Quad>,
    persp_drag: Option<usize>,
    texture: Option<egui::TextureHandle>,
    layer_thumb_cache: HashMap<LayerId, ((u64, i64, i64), egui::TextureHandle)>,
    dirty: bool,
    last_paint: Option<(f32, f32)>,
    paint_prev: Option<(f32, f32)>,
    info_pointer: Option<(f32, f32)>,
    status: String,
    file: Option<PathBuf>,
    history: History,
    stroke_before: Option<TileImages>,
    mask_edit: bool,
    mask_overlay: bool,
    drag_layer: Option<LayerId>,
    drag_hover: Option<LayerId>,
    layer_prop_before: Option<Document>,
    layer_prop_dirty: bool,
    quick_mask: bool,
    quick_before: Option<Option<SelectionMask>>,
    // Selection Brush strokes paint selection alpha, never layer pixels.
    selection_brush_before: Option<Option<SelectionMask>>,
    selection_brush_buffer: Option<SelectionMask>,
    selection_brush_subtract: bool,
    adjust_preview_before: Option<Document>,
    sel_anchor: Option<(f32, f32)>,
    sel_current: Option<(f32, f32)>,
    lasso: Vec<[f64; 2]>,
    pen_anchors: Vec<PathAnchor>,
    pen_drag: Option<usize>,
    crop_rect: Option<[f32; 4]>,
    crop_drag: Option<(f32, f32)>,
    // Full Free Transform. `transform_box` is the source content box in
    // document space (x, y, w, h); the committed document is never mutated
    // while a transform is live — preview and commit share one core op.
    transform_box: Option<[f32; 4]>,
    transform_spec: FullTransformSpec,
    transform_handle: Option<TransformHandle>,
    transform_keep_aspect: bool,
    transform_ref: [f64; 2],
    transform_before: Option<Document>,
    transform_preview_key: Option<FullTransformSpec>,
    transform_preview_tex: Option<egui::TextureHandle>,
    transform_preview_size: (usize, usize),
    transform_committing: bool,
    transform_drag_start: Option<(f32, f32)>,
    transform_start_spec: FullTransformSpec,
    transform_start_box: [f32; 4],
    zoom: f32,
    pan: egui::Vec2,
    adjust: AdjustUi,
    select_ui: SelectUi,
    fx_open: bool,
    fx_shadow: bool,
    fx_size: f32,
    fx_distance: f32,
    fx_angle: f32,
    fx_opacity: f32,
    fx_color: [u8; 3],
    fx_stroke: bool,
    fx_stroke_size: f32,
    fx_stroke_opacity: f32,
    fx_stroke_color: [u8; 3],
    fx_glow: bool,
    fx_glow_size: f32,
    fx_glow_opacity: f32,
    fx_glow_color: [u8; 3],
    fx_fill: bool,
    fx_fill_color: [u8; 3],
    fx_fill_opacity: f32,
    fx_grad: bool,
    fx_grad_color1: [u8; 3],
    fx_grad_color2: [u8; 3],
    fx_grad_angle: f32,
    fx_grad_opacity: f32,
    fx_grad_reverse: bool,
    fx_inner_shadow: bool,
    fx_inner_size: f32,
    fx_inner_distance: f32,
    fx_inner_angle: f32,
    fx_inner_opacity: f32,
    fx_inner_color: [u8; 3],
    fx_inner_glow: bool,
    fx_inner_glow_size: f32,
    fx_inner_glow_choke: f32,
    fx_inner_glow_opacity: f32,
    fx_inner_glow_color: [u8; 3],
    fx_bevel: bool,
    fx_bevel_size: f32,
    fx_bevel_angle: f32,
    fx_bevel_down: bool,
    fx_bevel_highlight: [u8; 3],
    fx_bevel_highlight_opacity: f32,
    fx_bevel_shadow: [u8; 3],
    fx_bevel_shadow_opacity: f32,
    filter_dialog: Option<FilterDialog>,
    fill_dialog: FillLayerDialog,
    filter_index: usize,
    filter_amount: f32,
    stack_selected: Option<usize>,
    autosave: AutosaveScheduler,
    autosave_path: PathBuf,
    text: TextDraft,
    runs: TextRunsDraft,
    clipboard: Option<ClipImage>,
    resize_open: bool,
    resize_canvas: bool,
    resize_w: i32,
    resize_h: i32,
    resize_anchor: usize,
    new_open: bool,
    new_preset: usize,
    new_w: i64,
    new_h: i64,
    new_white: bool,
    tabs: Vec<Option<TabState>>,
    tab_index: usize,
    doc_name: String,
    overview_open: bool,
    overview_cards: Vec<OverviewCard>,
    overview_dirty: bool,
    overview_epoch: u64,
}

/// Downscale straight RGBA pixels with a box filter. Never upscales.
fn layer_thumb_key(grid: &guazzo_core::tile::TileGrid, doc_w: i64, doc_h: i64) -> (u64, i64, i64) {
    let w = grid.width() as i64;
    let h = grid.height() as i64;
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for gy in 0..4 {
        for gx in 0..4 {
            let x = if w > 1 { (gx * (w - 1)) / 3 } else { 0 };
            let y = if h > 1 { (gy * (h - 1)) / 3 } else { 0 };
            if let Some(px) = grid.pixel(x, y) {
                for c in px {
                    hash ^= c as u64;
                    hash = hash.wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    }
    (hash, doc_w, doc_h)
}

fn thumbnail_rgba(
    src: &[u8],
    sw: usize,
    sh: usize,
    max_w: usize,
    max_h: usize,
) -> Option<(Vec<u8>, usize, usize)> {
    if sw == 0 || sh == 0 || max_w == 0 || max_h == 0 || src.len() < sw * sh * 4 {
        return None;
    }
    let scale = (max_w as f32 / sw as f32)
        .min(max_h as f32 / sh as f32)
        .min(1.0);
    let tw = ((sw as f32 * scale).round() as usize).max(1).min(sw);
    let th = ((sh as f32 * scale).round() as usize).max(1).min(sh);
    let mut out = vec![0u8; tw * th * 4];
    for dy in 0..th {
        let sy0 = dy * sh / th;
        let sy1 = ((dy + 1) * sh / th).max(sy0 + 1).min(sh);
        for dx in 0..tw {
            let sx0 = dx * sw / tw;
            let sx1 = ((dx + 1) * sw / tw).max(sx0 + 1).min(sw);
            let mut sum = [0u64; 4];
            let mut n = 0u64;
            for y in sy0..sy1 {
                for x in sx0..sx1 {
                    let i = (y * sw + x) * 4;
                    for c in 0..4 {
                        sum[c] += src[i + c] as u64;
                    }
                    n += 1;
                }
            }
            let o = (dy * tw + dx) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + n / 2) / n.max(1)) as u8;
            }
        }
    }
    Some((out, tw, th))
}

/// Union two document rects, keeping `None` for an empty side.
impl GuazzoApp {
    /// The effective brush recipe: the stored panel settings overridden by the
    /// canonical toolbar sliders (which predate the panel).
    fn resolved_brush_settings(&self) -> BrushSettings {
        let mut settings = self.brush_settings.clone();
        // The toolbar Size is a radius; core tip size is a diameter.
        settings.tip.size = self.brush_size as f64 * 2.0;
        settings.tip.hardness = self.brush_hardness as f64;
        settings.scattering.scatter = self.brush_scatter as f64;
        settings.scattering.count = self.brush_count.max(1.0) as f64;
        settings.scattering.on = settings.scattering.on || self.brush_scatter > 0.0;
        settings.smoothing = self.brush_smooth as f64;
        settings.dual.scale = self.brush_dual_scale as f64;
        settings.dual.on = self.brush_dual_tip != DualTipKind::None;
        settings
    }

    /// Photoshop-style brush panel. Only controls the stroke engine honours are
    /// shown: Build-up, Protect Texture and Color-per-tip are omitted until the
    /// engine supports them, and round-tip-only fields are disabled for image
    /// tips instead of pretending to work.
    fn brush_settings_panel(&mut self, ui: &mut egui::Ui) {
        let mut settings = self.resolved_brush_settings();
        let image_tip = self.brush_tip != BrushTipKind::Round;
        let pencil = self.tool == Tool::Pencil;

        egui::CollapsingHeader::new("Brush Tip Shape")
            .default_open(true)
            .show(ui, |ui| {
                let mut size = self.brush_size;
                if ui
                    .add(
                        egui::Slider::new(&mut size, 1.0..=256.0)
                            .logarithmic(true)
                            .text("Size"),
                    )
                    .changed()
                {
                    self.brush_size = size;
                }
                let mut hardness = self.brush_hardness;
                if ui
                    .add(egui::Slider::new(&mut hardness, 0.0..=100.0).text("Hardness"))
                    .changed()
                {
                    self.brush_hardness = hardness;
                }
                ui.add(egui::Slider::new(&mut settings.tip.spacing, 1.0..=200.0).text("Spacing %"))
                    .on_hover_text("Dab spacing as a percentage of the tip size");
                ui.add_enabled(
                    !image_tip,
                    egui::Slider::new(&mut settings.tip.angle, -180.0..=180.0).text("Angle"),
                )
                .on_disabled_hover_text("round tip only");
                ui.add_enabled(
                    !image_tip,
                    egui::Slider::new(&mut settings.tip.roundness, 5.0..=100.0).text("Roundness"),
                )
                .on_disabled_hover_text("round tip only");
            });

        egui::CollapsingHeader::new("Shape Dynamics").show(ui, |ui| {
            ui.checkbox(&mut settings.shape.on, "Shape Dynamics");
            ui.add_enabled_ui(settings.shape.on, |ui| {
                ui.add(
                    egui::Slider::new(&mut settings.shape.size_jitter, 0.0..=100.0)
                        .text("Size Jitter"),
                );
                brush_control_row(
                    ui,
                    "shape_size_control",
                    "Size Control",
                    &mut settings.shape.size_control,
                );
                ui.add(
                    egui::Slider::new(&mut settings.shape.min_diameter, 1.0..=100.0)
                        .text("Min Diameter"),
                );
                ui.add_enabled(
                    !image_tip,
                    egui::Slider::new(&mut settings.shape.angle_jitter, 0.0..=100.0)
                        .text("Angle Jitter"),
                )
                .on_disabled_hover_text("round tip only");
                brush_control_row(
                    ui,
                    "shape_angle_control",
                    "Angle Control",
                    &mut settings.shape.angle_control,
                );
                ui.add_enabled(
                    !image_tip,
                    egui::Slider::new(&mut settings.shape.roundness_jitter, 0.0..=100.0)
                        .text("Roundness Jitter"),
                )
                .on_disabled_hover_text("round tip only");
                brush_control_row(
                    ui,
                    "shape_roundness_control",
                    "Roundness Control",
                    &mut settings.shape.roundness_control,
                );
            });
        });

        egui::CollapsingHeader::new("Scattering").show(ui, |ui| {
            let mut on = settings.scattering.on;
            if ui.checkbox(&mut on, "Scattering").changed() {
                settings.scattering.on = on;
                if !on {
                    // The bar Scatter slider is canonical: clearing it is the
                    // only way to switch scattering off for good.
                    settings.scattering.scatter = 0.0;
                    self.brush_scatter = 0.0;
                }
            }
            ui.add_enabled_ui(settings.scattering.on, |ui| {
                let mut scatter = self.brush_scatter;
                if ui
                    .add(egui::Slider::new(&mut scatter, 0.0..=100.0).text("Scatter"))
                    .changed()
                {
                    self.brush_scatter = scatter;
                }
                ui.checkbox(&mut settings.scattering.both_axes, "Both Axes");
                let mut count = self.brush_count;
                if ui
                    .add(
                        egui::Slider::new(&mut count, 1.0..=20.0)
                            .step_by(1.0)
                            .text("Count"),
                    )
                    .changed()
                {
                    self.brush_count = count;
                }
                ui.add(
                    egui::Slider::new(&mut settings.scattering.count_jitter, 0.0..=100.0)
                        .text("Count Jitter"),
                );
                brush_control_row(
                    ui,
                    "scatter_control",
                    "Control",
                    &mut settings.scattering.control,
                );
            });
        });

        egui::CollapsingHeader::new("Texture").show(ui, |ui| {
            ui.add_enabled(
                !pencil,
                egui::Checkbox::new(&mut settings.texture.on, "Texture"),
            )
            .on_disabled_hover_text("Pencil has no texture");
            ui.add_enabled_ui(!pencil && settings.texture.on, |ui| {
                egui::ComboBox::from_id_salt("panel_grain")
                    .selected_text(grain_label(settings.texture.grain))
                    .show_ui(ui, |ui| {
                        for kind in [GrainKind::Fine, GrainKind::Coarse, GrainKind::Chalk] {
                            ui.selectable_value(
                                &mut settings.texture.grain,
                                kind,
                                grain_label(kind),
                            );
                        }
                    });
                ui.add(egui::Slider::new(&mut settings.texture.scale, 10.0..=400.0).text("Scale"));
                ui.add(egui::Slider::new(&mut settings.texture.depth, 1.0..=100.0).text("Depth"));
                ui.checkbox(&mut settings.texture.invert, "Invert");
            });
        });

        egui::CollapsingHeader::new("Dual Brush").show(ui, |ui| {
            let mut dual_on = self.brush_dual_tip != DualTipKind::None;
            if ui.checkbox(&mut dual_on, "Dual Brush").changed() {
                if dual_on {
                    if self.brush_dual_tip == DualTipKind::None {
                        self.brush_dual_tip = DualTipKind::Chalk;
                    }
                } else {
                    self.brush_dual_tip = DualTipKind::None;
                }
            }
            ui.add_enabled_ui(self.brush_dual_tip != DualTipKind::None, |ui| {
                egui::ComboBox::from_id_salt("panel_dual_tip")
                    .selected_text(self.brush_dual_tip.label())
                    .show_ui(ui, |ui| {
                        for tip in DualTipKind::ALL {
                            ui.selectable_value(&mut self.brush_dual_tip, tip, tip.label());
                        }
                    });
                ui.add(
                    egui::Slider::new(&mut self.brush_dual_scale, 10.0..=100.0).text("2nd size"),
                );
            });
        });

        egui::CollapsingHeader::new("Color Dynamics").show(ui, |ui| {
            ui.checkbox(&mut settings.colour.on, "Color Dynamics");
            ui.add_enabled_ui(settings.colour.on, |ui| {
                ui.add(
                    egui::Slider::new(&mut settings.colour.fg_bg, 0.0..=100.0).text("Fg/Bg Jitter"),
                );
                ui.add(egui::Slider::new(&mut settings.colour.hue, 0.0..=100.0).text("Hue Jitter"));
                ui.add(
                    egui::Slider::new(&mut settings.colour.saturation, 0.0..=100.0)
                        .text("Saturation Jitter"),
                );
                ui.add(
                    egui::Slider::new(&mut settings.colour.brightness, 0.0..=100.0)
                        .text("Brightness Jitter"),
                );
                ui.add(egui::Slider::new(&mut settings.colour.purity, 0.0..=100.0).text("Purity"));
            });
        });

        egui::CollapsingHeader::new("Transfer").show(ui, |ui| {
            ui.checkbox(&mut settings.transfer.on, "Transfer");
            ui.add_enabled_ui(settings.transfer.on, |ui| {
                ui.add(
                    egui::Slider::new(&mut settings.transfer.opacity_jitter, 0.0..=100.0)
                        .text("Opacity Jitter"),
                );
                brush_control_row(
                    ui,
                    "transfer_opacity_control",
                    "Opacity Control",
                    &mut settings.transfer.opacity_control,
                );
                ui.add(
                    egui::Slider::new(&mut settings.transfer.flow_jitter, 0.0..=100.0)
                        .text("Flow Jitter"),
                );
                brush_control_row(
                    ui,
                    "transfer_flow_control",
                    "Flow Control",
                    &mut settings.transfer.flow_control,
                );
            });
        });

        egui::CollapsingHeader::new("Brush Pose").show(ui, |ui| {
            ui.checkbox(&mut settings.pose.on, "Brush Pose");
            ui.add_enabled_ui(settings.pose.on, |ui| {
                ui.add(
                    egui::Slider::new(&mut settings.pose.pressure, 0.0..=100.0).text("Pressure"),
                );
                ui.add(egui::Slider::new(&mut settings.pose.tilt_x, -60.0..=60.0).text("Tilt X"));
                ui.add(egui::Slider::new(&mut settings.pose.tilt_y, -60.0..=60.0).text("Tilt Y"));
            });
        });

        ui.separator();
        ui.add_enabled(
            !pencil,
            egui::Slider::new(&mut settings.noise, 0.0..=100.0).text("Noise"),
        )
        .on_disabled_hover_text("Pencil has no noise");
        ui.add_enabled(
            !pencil,
            egui::Checkbox::new(&mut settings.wet_edges, "Wet Edges"),
        )
        .on_disabled_hover_text("Pencil has no wet edges");
        let mut smooth = self.brush_smooth;
        if ui
            .add(egui::Slider::new(&mut smooth, 0.0..=90.0).text("Smoothing"))
            .changed()
        {
            self.brush_smooth = smooth;
        }

        // Mirror the canonical bar controls back so the two surfaces cannot
        // disagree after an edit in either one.
        settings.tip.size = self.brush_size as f64 * 2.0;
        settings.tip.hardness = self.brush_hardness as f64;
        settings.scattering.scatter = self.brush_scatter as f64;
        settings.scattering.count = self.brush_count.max(1.0) as f64;
        settings.scattering.on = settings.scattering.on || self.brush_scatter > 0.0;
        settings.dual.on = self.brush_dual_tip != DualTipKind::None;
        settings.dual.scale = self.brush_dual_scale as f64;
        settings.smoothing = self.brush_smooth as f64;
        self.brush_settings = settings;
    }

    /// The dock panel and the floating window share widget ids, so only one
    /// of them may draw the brush controls at a time.
    fn dock_brush_shows_controls(&self) -> bool {
        !self.brush_settings_open
    }

    /// Closing the floating window hands the shared brush controls back to
    /// the dock panel.
    fn apply_brush_settings_open(&mut self, open: bool) {
        self.brush_settings_open = open;
    }

    /// Everything that changes the floating preview mark.
    fn brush_preview_key(&self) -> BrushPreviewKey {
        (
            self.resolved_brush_settings(),
            self.brush_tip,
            self.brush_dual_tip,
            self.color,
            self.color2,
            self.brush_opacity,
            self.brush_flow,
        )
    }

    /// Rebuild the stroke preview only when the recipe or tip changes; one
    /// rebuild stamps a 48-sample wavy stroke into a 300x64 tile grid.
    fn refresh_brush_preview(&mut self, ctx: &egui::Context) {
        const W: usize = 300;
        const H: usize = 64;
        let key = self.brush_preview_key();
        if self.brush_preview_key.as_ref() == Some(&key) {
            return;
        }
        let Ok(mut grid) = guazzo_core::tile::TileGrid::new(W as i64, H as i64) else {
            self.brush_preview_key = None;
            self.brush_preview_tex = None;
            return;
        };
        let settings = &key.0;
        let eraser = self.tool == Tool::Eraser;
        let pencil = self.tool == Tool::Pencil;
        // The eraser preview paints grey and then clears through it, so the
        // mark reads as an erased hole rather than a grey stroke.
        let colour = if eraser { [140, 140, 140] } else { self.color };
        let grain = if settings.texture.on && !pencil {
            Some(GrainSpec {
                data: grain_texture(settings.texture.grain),
                scale: settings.texture.scale,
                depth: settings.texture.depth,
                invert: settings.texture.invert,
            })
        } else {
            None
        };
        if eraser {
            let mut fill = DabOptions::new(0.0, H as f64 / 2.0, 40.0, colour, "normal");
            fill.hardness = 1.0;
            for gx in 0..(W as i64 / 40 + 2) {
                fill.x = (gx * 40) as f64;
                let _ = stamp_dab(&mut grid, &fill, None);
            }
        }
        let alpha = (self.brush_opacity as f64 / 100.0) * (self.brush_flow as f64 / 100.0);
        let radius = (settings.tip.size / 2.0).clamp(1.0, 28.0);
        for i in 0..48 {
            let t = i as f64 / 47.0;
            let x = 16.0 + t * (W as f64 - 32.0);
            let y = H as f64 / 2.0 + (i as f64 * 0.35).sin() * 12.0;
            let base = DabBase {
                x,
                y,
                radius,
                alpha,
                color: colour,
                pressure: 1.0,
                tilt: 0.0,
                direction: None,
            };
            let seed = (x.to_bits() ^ y.to_bits().rotate_left(16)) as u32;
            for v in scattered_dabs(settings, &base, seed) {
                let mut d = DabOptions::new(
                    v.x,
                    v.y,
                    v.radius,
                    v.color,
                    if eraser { "clear" } else { "normal" },
                );
                d.hardness = (settings.tip.hardness / 100.0).clamp(0.0, 1.0);
                d.hard = pencil;
                d.alpha = v.alpha;
                d.tip = tip_for(self.brush_tip);
                d.ellipse = (d.tip.is_none() && (v.ratio < 0.999 || v.angle.abs() > 1e-9))
                    .then_some(Stretch {
                        angle: v.angle,
                        ratio: v.ratio,
                    });
                d.texture = grain.as_ref();
                d.noise = if pencil { 0.0 } else { settings.noise / 100.0 };
                d.wet_edges = if pencil || !settings.wet_edges {
                    0.0
                } else {
                    1.0
                };
                d.dual = if settings.dual.on {
                    dual_tip_for(self.brush_dual_tip)
                } else {
                    None
                };
                d.dual_scale = settings.dual.scale / 100.0;
                let _ = stamp_dab(&mut grid, &d, None);
            }
        }
        let mut stamped = vec![0u8; W * H * 4];
        if grid
            .read_rect(0, 0, W as i64, H as i64, &mut stamped)
            .is_err()
        {
            self.brush_preview_key = None;
            self.brush_preview_tex = None;
            return;
        }
        // Composite over a grey checkerboard so light and dark strokes both
        // stay visible, the way the Photoshop preview strip does.
        let mut pixels = vec![0u8; W * H * 4];
        for y in 0..H {
            for x in 0..W {
                let o = (y * W + x) * 4;
                let bg = if ((x / 8) + (y / 8)) % 2 == 0 {
                    180u8
                } else {
                    145u8
                };
                let a = stamped[o + 3] as f32 / 255.0;
                for c in 0..3 {
                    pixels[o + c] = (stamped[o + c] as f32 * a + bg as f32 * (1.0 - a))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
                pixels[o + 3] = 255;
            }
        }
        let image = egui::ColorImage::from_rgba_unmultiplied([W, H], &pixels);
        match &mut self.brush_preview_tex {
            Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
            None => {
                self.brush_preview_tex = Some(ctx.load_texture(
                    "brush-settings-preview",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.brush_preview_key = Some(key);
    }

    /// Finish a dock drag: choose the insertion slot from the pointer,
    /// reorder on release, and paint the insertion line while dragging.
    fn panel_follow_drag(&mut self, ui: &egui::Ui, header_rects: &[(PanelKind, egui::Rect)]) {
        let Some(dragged) = self.panel_drag else {
            self.panel_hover = None;
            return;
        };
        let released = ui.input(|i| i.pointer.any_released());
        let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
            if released {
                self.panel_drag = None;
                self.panel_hover = None;
            }
            return;
        };
        let mut insert_at = header_rects.iter().filter(|(k, _)| *k != dragged).count();
        let mut line_y = header_rects
            .iter()
            .rev()
            .find(|(k, _)| *k != dragged)
            .map(|(_, rect)| rect.bottom());
        let mut seen = 0;
        for (kind, rect) in header_rects {
            if *kind == dragged {
                continue;
            }
            if pos.y < rect.center().y {
                insert_at = seen;
                line_y = Some(rect.top());
                break;
            }
            seen += 1;
        }
        self.panel_hover = header_rects
            .iter()
            .find(|(kind, rect)| *kind != dragged && rect.contains(pos))
            .map(|(kind, _)| *kind);
        if released {
            move_panel_to(&mut self.panel_order, dragged, insert_at);
            self.panel_drag = None;
            self.panel_hover = None;
            return;
        }
        let bounds = ui.max_rect();
        if let Some(y) = line_y {
            ui.painter().line_segment(
                [
                    egui::pos2(bounds.min.x + 4.0, y),
                    egui::pos2(bounds.max.x - 4.0, y),
                ],
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(90, 160, 255)),
            );
        }
        if let Some(hover) = self.panel_hover {
            if let Some((_, rect)) = header_rects.iter().find(|(kind, _)| *kind == hover) {
                ui.painter().rect_filled(
                    *rect,
                    3.0,
                    egui::Color32::from_rgba_unmultiplied(90, 160, 255, 36),
                );
            }
        }
    }

    /// Body of one right-dock panel. The composite is shared per frame so the
    /// histogram and the Info readout rasterise once.
    fn dock_panel_body(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        composite: Option<&[u8]>,
        kind: PanelKind,
    ) {
        match kind {
            PanelKind::Layers => {
                self.layers_panel(ui, ctx);
            }
            PanelKind::History => {
                let labels = self.history.labels();
                let position = self.history.position();
                egui::ScrollArea::vertical()
                    .id_salt("history_scroll")
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width() - 12.0);
                        for (i, label) in labels.iter().enumerate() {
                            if ui
                                .add(egui::Button::selectable(i < position, label).truncate())
                                .clicked()
                            {
                                self.history.jump_to(i, &mut self.doc);
                                self.dirty = true;
                            }
                        }
                    });
            }
            PanelKind::Histogram => {
                let Some(rgba) = composite else {
                    ui.label("No composite available");
                    return;
                };
                let stats = sample_histogram(rgba);
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 48.0),
                    egui::Sense::hover(),
                );
                let bar = rect.width() / 32.0;
                // Luma bars keep the original silhouette; the
                // channel curves are normalised per channel.
                let peak = stats.luma.iter().copied().max().unwrap_or(1).max(1);
                for (i, count) in stats.luma.iter().enumerate() {
                    let h = (47.0 * (*count as f32 / peak as f32)).max(1.0);
                    let r = egui::Rect::from_min_max(
                        egui::pos2(rect.min.x + i as f32 * bar, rect.max.y - h),
                        egui::pos2(rect.min.x + (i + 1) as f32 * bar, rect.max.y),
                    );
                    ui.painter()
                        .rect_filled(r, 0.0, egui::Color32::from_rgb(90, 160, 255));
                }
                let curve = |bins: &[u32; 32], colour: egui::Color32| {
                    let peak = bins.iter().copied().max().unwrap_or(1).max(1);
                    let points: Vec<egui::Pos2> = bins
                        .iter()
                        .enumerate()
                        .map(|(i, count)| {
                            let h = 47.0 * (*count as f32 / peak as f32);
                            egui::pos2(rect.min.x + (i as f32 + 0.5) * bar, rect.max.y - h)
                        })
                        .collect();
                    ui.painter().add(egui::Shape::line(
                        points,
                        egui::Stroke::new(1.5_f32, colour),
                    ));
                };
                curve(&stats.red, egui::Color32::from_rgb(255, 96, 96));
                curve(&stats.green, egui::Color32::from_rgb(96, 230, 120));
                curve(&stats.blue, egui::Color32::from_rgb(120, 150, 255));
                ui.painter().text(
                    rect.min + egui::vec2(3.0, 2.0),
                    egui::Align2::LEFT_TOP,
                    format!(
                        "clip  blk {}  wht {}",
                        stats.clipped_black, stats.clipped_white
                    ),
                    egui::FontId::proportional(10.0),
                    egui::Color32::from_gray(235),
                );
            }
            PanelKind::Info => {
                ui.add(
                    egui::Label::new(format!(
                        "Canvas      {} x {}",
                        self.doc.width, self.doc.height
                    ))
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(format!("Layers      {}", self.doc.all_layers().len()))
                        .truncate(),
                );
                ui.add(
                    egui::Label::new(format!("Zoom        {:.0}%", self.zoom * 100.0)).truncate(),
                );
                ui.add(egui::Label::new(format!("Tool        {}", self.tool_label())).truncate());
                ui.add(
                    egui::Label::new(format!(
                        "Selection   {}",
                        if self.doc.selection.is_some() {
                            "Active"
                        } else {
                            "None"
                        }
                    ))
                    .truncate(),
                );
                match self.info_pointer {
                    Some((x, y)) => {
                        ui.add(
                            egui::Label::new(format!("Pointer     {:.0}, {:.0}", x, y)).truncate(),
                        );
                        let colour = composite.and_then(|rgba| {
                            sample_color(
                                rgba,
                                self.doc.width as usize,
                                self.doc.height as usize,
                                x as i64,
                                y as i64,
                                1,
                            )
                        });
                        ui.add(
                            egui::Label::new(match colour {
                                Some(c) => {
                                    format!("Colour      #{:02x}{:02x}{:02x}", c.r, c.g, c.b)
                                }
                                None => "Colour      -".into(),
                            })
                            .truncate(),
                        );
                    }
                    None => {
                        ui.add(egui::Label::new("Pointer     -").truncate());
                        ui.add(egui::Label::new("Colour      -").truncate());
                    }
                }
                let extent = self
                    .doc
                    .selection
                    .as_ref()
                    .and_then(|m| m.bbox())
                    .map(|b| format!("Extent      {} x {} at {}, {}", b.w, b.h, b.x, b.y))
                    .unwrap_or_else(|| "Extent      -".into());
                ui.add(egui::Label::new(extent).truncate());
            }
            PanelKind::Adjustments => {
                egui::ComboBox::from_id_salt("adjust_panel_kind")
                    .selected_text(format!("{:?}", self.adjust.kind))
                    .show_ui(ui, |ui| {
                        for (kind, name) in [
                            (AdjustKind::BrightnessContrast, "Brightness / Contrast"),
                            (AdjustKind::Levels, "Levels"),
                            (AdjustKind::Curves, "Curves"),
                            (AdjustKind::Exposure, "Exposure"),
                            (AdjustKind::Vibrance, "Vibrance"),
                            (AdjustKind::HueSat, "Hue / Saturation"),
                            (AdjustKind::ColorBalance, "Colour Balance"),
                            (AdjustKind::BlackWhite, "Black & White"),
                            (AdjustKind::PhotoFilter, "Photo Filter"),
                            (AdjustKind::Invert, "Invert"),
                            (AdjustKind::Posterize, "Posterize"),
                            (AdjustKind::Threshold, "Threshold"),
                            (AdjustKind::Desaturate, "Desaturate"),
                            (AdjustKind::GradientMap, "Gradient Map"),
                            (AdjustKind::ChannelMixer, "Channel Mixer"),
                            (AdjustKind::SelectiveColour, "Selective Colour"),
                            (AdjustKind::ColorLookup, "Colour Lookup"),
                        ] {
                            if ui
                                .selectable_label(self.adjust.kind == kind, name)
                                .clicked()
                            {
                                self.adjust.kind = kind;
                            }
                        }
                    });
                ui.add(
                    egui::Slider::new(&mut self.adjust.brightness, -100.0..=100.0)
                        .text("Brightness"),
                );
                ui.add(
                    egui::Slider::new(&mut self.adjust.contrast, -100.0..=100.0).text("Contrast"),
                );
                if ui.button("Open adjustments...").clicked() {
                    self.adjust.open = true;
                }
            }
            PanelKind::Tonal => {
                ui.add(egui::Slider::new(&mut self.adjust.in_black, 0.0..=255.0).text("In black"));
                ui.add(egui::Slider::new(&mut self.adjust.in_white, 0.0..=255.0).text("In white"));
                ui.add(egui::Slider::new(&mut self.adjust.gamma, 0.1..=3.0).text("Gamma"));
                if ui.button("Levels...").clicked() {
                    self.adjust.kind = AdjustKind::Levels;
                    self.adjust.open = true;
                }
            }
            PanelKind::Filters => {
                let chosen = self.filter_index.min(FILTER_SPECS.len() - 1);
                let mut next = chosen;
                egui::ComboBox::from_id_salt("filter_picker")
                    .selected_text(FILTER_SPECS[chosen].label)
                    .width(ui.available_width().min(240.0))
                    .show_ui(ui, |ui| {
                        for (i, spec) in FILTER_SPECS.iter().enumerate() {
                            ui.selectable_value(&mut next, i, spec.label);
                        }
                    });
                if next != chosen {
                    self.filter_index = next;
                    self.filter_amount = FILTER_SPECS[next].default;
                }
                let spec = &FILTER_SPECS[self.filter_index.min(FILTER_SPECS.len() - 1)];
                if spec.max > spec.min {
                    ui.add(
                        egui::Slider::new(&mut self.filter_amount, spec.min..=spec.max)
                            .text("Amount"),
                    );
                }
                if ui.button("Open filters...").clicked() {
                    self.filter_dialog = Some(FilterDialog {
                        spec: self.filter_index.min(FILTER_SPECS.len() - 1),
                        amount: self.filter_amount,
                    });
                }
                if ui.button("Add to stack").clicked() {
                    self.add_filter_to_stack();
                }
                let stack = self
                    .doc
                    .find(self.active)
                    .map(|l| l.filter_stack.clone())
                    .unwrap_or_default();
                if stack.is_empty() {
                    ui.label("Stack: empty (preview only)");
                } else {
                    ui.label(format!("Stack ({}):", stack.len()));
                    for (i, recipe) in stack.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let mut enabled = recipe.enabled;
                            if ui.checkbox(&mut enabled, "").clicked() {
                                self.set_filter_enabled(i, enabled);
                            }
                            let name = FilterOp::from_id(&recipe.id)
                                .and_then(|op| FILTER_SPECS.iter().find(|s| s.op == op))
                                .map(|s| s.label)
                                .unwrap_or(recipe.id.as_str());
                            ui.add(
                                egui::Label::new(format!(
                                    "{name} {}",
                                    recipe.amount.round() as i64
                                ))
                                .truncate(),
                            );
                            if ui.small_button("↑").clicked() {
                                self.move_filter(i, -1);
                            }
                            if ui.small_button("↓").clicked() {
                                self.move_filter(i, 1);
                            }
                            if ui.small_button("×").clicked() {
                                self.remove_filter(i);
                            }
                        });
                    }
                    if ui.button("Bake Filters").clicked() {
                        self.bake_filters();
                    }
                }
            }
            PanelKind::Colour => {
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut self.color);
                    ui.label(format!(
                        "#{:02x}{:02x}{:02x}",
                        self.color[0], self.color[1], self.color[2]
                    ));
                });
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut self.color2);
                    ui.label(format!(
                        "#{:02x}{:02x}{:02x}",
                        self.color2[0], self.color2[1], self.color2[2]
                    ));
                });
            }
            PanelKind::Brush => {
                if !self.dock_brush_shows_controls() {
                    ui.label("Brush settings are open in the floating window");
                } else if matches!(self.tool, Tool::Brush | Tool::Eraser | Tool::Pencil) {
                    self.brush_settings_panel(ui);
                } else {
                    ui.label("Dynamics apply to Brush, Eraser and Pencil");
                }
            }
        }
    }

    fn toolbar_controls(&mut self, ui: &mut egui::Ui, page: usize) {
        let can_edit_text = self
            .doc
            .find(self.active)
            .is_some_and(|l| l.text_data.is_some());
        let brush_like = matches!(
            self.tool,
            Tool::Brush
                | Tool::Eraser
                | Tool::Pencil
                | Tool::PatternStamp
                | Tool::Mixer
                | Tool::Clone
                | Tool::Heal
                | Tool::MagicErase
                | Tool::BgErase
                | Tool::ColourReplace
                | Tool::Dodge
                | Tool::Burn
                | Tool::Sponge
                | Tool::Blur
                | Tool::Sharpen
                | Tool::Smudge
                | Tool::RedEye
                | Tool::SelectionBrush
        );

        if page == 0 {
            if ui
                .add_enabled(self.history.can_undo(), egui::Button::new("Undo"))
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(self.history.can_redo(), egui::Button::new("Redo"))
                .clicked()
            {
                self.redo();
            }
            ui.separator();
            if ui.button("All").clicked() {
                self.select_all();
            }
            if ui.button("None").clicked() {
                self.deselect();
            }
            if ui.button("Invert").clicked() {
                self.invert_selection();
            }
            ui.separator();
            ui.label(self.tool_label());
            if brush_like && ui.button("Brush Settings").clicked() {
                self.brush_settings_open = true;
            }
            if self.tool == Tool::Shape {
                egui::ComboBox::from_id_salt("shape_kind")
                    .selected_text(format!("{:?}", self.shape_kind))
                    .show_ui(ui, |ui| {
                        for (kind, name) in [
                            (ShapeKind::Rectangle, "Rectangle"),
                            (ShapeKind::Rounded, "Rounded Rectangle"),
                            (ShapeKind::Ellipse, "Ellipse"),
                            (ShapeKind::Line, "Line"),
                            (ShapeKind::Polygon, "Polygon"),
                            (ShapeKind::Star, "Star"),
                        ] {
                            if ui.selectable_label(self.shape_kind == kind, name).clicked() {
                                self.shape_kind = kind;
                            }
                        }
                    });
            }
            if self.tool == Tool::Magnetic {
                ui.label("Snap radius");
                ui.add(egui::Slider::new(&mut self.magnetic_radius, 1.0..=40.0));
            }
            if self.tool == Tool::Pen
                && self.pen_anchors.len() >= 3
                && ui.button("Close Path").clicked()
            {
                self.commit_pen_path();
            }
            if self.crop_rect.is_some() && ui.button("Apply Crop").clicked() {
                self.apply_crop();
            }
            if self.tool == Tool::Perspective && ui.button("Apply Perspective").clicked() {
                if let Some(quad) = self.persp_quad.take() {
                    self.apply_perspective_quad(quad);
                }
            }
            if can_edit_text && ui.button("Edit Text").clicked() {
                self.edit_text_layer();
            }
            ui.separator();
            if self.tool == Tool::Gradient {
                egui::ComboBox::from_id_salt("gradient_kind")
                    .selected_text(if self.gradient_radial {
                        "Radial"
                    } else {
                        "Linear"
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.gradient_radial, false, "Linear");
                        ui.selectable_value(&mut self.gradient_radial, true, "Radial");
                    });
                ui.label("From");
                ui.color_edit_button_srgb(&mut self.color);
                ui.add(
                    egui::Slider::new(&mut self.gradient_from_alpha, 0.0..=100.0).show_value(true),
                );
                ui.label("To");
                ui.color_edit_button_srgb(&mut self.color2);
                ui.add(
                    egui::Slider::new(&mut self.gradient_to_alpha, 0.0..=100.0).show_value(true),
                );
                ui.label("Angle");
                ui.add(egui::Slider::new(&mut self.gradient_angle, -180.0..=180.0));
                ui.label("Gradient (G) - drag on the canvas to set from/to");
            } else if brush_like {
                // Shared brush settings — every brush-like tool exposes these.
                ui.label("Size");
                ui.add(egui::Slider::new(&mut self.brush_size, 1.0..=256.0).logarithmic(true));
                ui.separator();
                ui.label("Hardness");
                ui.add(egui::Slider::new(&mut self.brush_hardness, 0.0..=100.0));
                ui.label("Opacity");
                ui.add(egui::Slider::new(&mut self.brush_opacity, 0.0..=100.0));
                ui.separator();
            } else {
                match self.tool {
                    Tool::Shape => {
                        ui.label("Fill");
                        ui.color_edit_button_srgb(&mut self.color);
                        ui.label("Stroke");
                        ui.color_edit_button_srgb(&mut self.color2);
                        ui.label("Width");
                        ui.add(egui::Slider::new(&mut self.shape_stroke_width, 0.0..=40.0));
                        match self.shape_kind {
                            ShapeKind::Polygon | ShapeKind::Star => {
                                ui.label("Sides");
                                ui.add(
                                    egui::Slider::new(&mut self.shape_sides, 3.0..=24.0)
                                        .step_by(1.0),
                                );
                            }
                            ShapeKind::Rounded => {
                                ui.label("Radius");
                                ui.add(egui::Slider::new(&mut self.shape_radius, 0.0..=200.0));
                            }
                            ShapeKind::Rectangle | ShapeKind::Ellipse | ShapeKind::Line => {}
                        }
                        ui.label("Shape - drag on the canvas to draw");
                    }
                    Tool::Fill => {
                        ui.label("Tolerance");
                        ui.add(egui::Slider::new(
                            &mut self.select_ui.tolerance,
                            0.0..=255.0,
                        ));
                        ui.checkbox(&mut self.contiguous, "Contiguous");
                        ui.label("Opacity");
                        ui.add(egui::Slider::new(&mut self.brush_opacity, 1.0..=100.0));
                        ui.label("Fill - click the canvas to flood a region");
                    }
                    Tool::Text => {
                        ui.label("Font");
                        let current_font = self.text.font.clone();
                        let mut chosen_font = current_font.clone();
                        egui::ComboBox::from_id_salt("toolbar_text_font")
                            .selected_text(current_font.clone())
                            .width(110.0)
                            .show_ui(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(320.0)
                                    .show(ui, |ui| {
                                        for family in text_tool::font_families() {
                                            ui.selectable_value(
                                                &mut chosen_font,
                                                family.clone(),
                                                family,
                                            );
                                        }
                                    });
                            });
                        if chosen_font != current_font {
                            self.text.font = chosen_font;
                        }
                        ui.toggle_value(&mut self.text.bold, "B")
                            .on_hover_text("Bold");
                        ui.toggle_value(&mut self.text.italic, "I")
                            .on_hover_text("Italic");
                        ui.toggle_value(&mut self.text.underline, "U")
                            .on_hover_text("Underline");
                        ui.toggle_value(&mut self.text.strike, "S")
                            .on_hover_text("Strikeout");
                        ui.separator();
                        ui.selectable_value(&mut self.text.align, TextAlign::Left, "L")
                            .on_hover_text("Align left");
                        ui.selectable_value(&mut self.text.align, TextAlign::Center, "C")
                            .on_hover_text("Align centre");
                        ui.selectable_value(&mut self.text.align, TextAlign::Right, "R")
                            .on_hover_text("Align right");
                        ui.label("Size");
                        ui.add(egui::Slider::new(&mut self.text.size, 8.0..=200.0));
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.text.color);
                    }
                    Tool::Eyedropper | Tool::Sampler => {
                        ui.label("Sample");
                        egui::ComboBox::from_id_salt("eyedropper_size")
                            .selected_text(format!("{} px", self.eyedropper_size))
                            .show_ui(ui, |ui| {
                                for size in [1_i64, 3, 5, 11] {
                                    ui.selectable_value(
                                        &mut self.eyedropper_size,
                                        size,
                                        format!("{} px", size),
                                    );
                                }
                            });
                        if self.tool == Tool::Sampler && ui.button("Clear").clicked() {
                            self.samples.clear();
                        }
                        ui.label("Click the canvas to sample a colour");
                    }
                    Tool::Patch => {
                        ui.label("Patch - drag from your selection to the source area");
                        if ui.button("Clear").clicked() {
                            self.patch_start = None;
                        }
                    }
                    Tool::Note => {
                        ui.label("Note - click the canvas to pin a note");
                        if ui.button("Clear").clicked() {
                            self.notes.clear();
                            self.note_draft.clear();
                            self.note_open = None;
                        }
                    }
                    Tool::Crop => {
                        ui.label("Crop - drag on the canvas to set the crop box");
                        if self.crop_rect.is_some() && ui.button("Cancel").clicked() {
                            self.crop_rect = None;
                            self.crop_drag = None;
                        }
                    }
                    Tool::Perspective => {
                        ui.label("Perspective - drag the four corners, then Apply Perspective");
                    }
                    Tool::Transform => {
                        ui.label("W");
                        ui.add(
                            egui::Slider::new(&mut self.transform_spec.scale_x, 0.05..=20.0)
                                .logarithmic(true),
                        );
                        ui.label("H");
                        ui.add(
                            egui::Slider::new(&mut self.transform_spec.scale_y, 0.05..=20.0)
                                .logarithmic(true),
                        );
                        ui.checkbox(&mut self.transform_keep_aspect, "Keep Aspect");
                        ui.separator();
                        ui.label("Angle");
                        ui.add(egui::Slider::new(
                            &mut self.transform_spec.angle_deg,
                            -180.0..=180.0,
                        ));
                        ui.separator();
                        let active = self.transform_box.is_some();
                        if ui.add_enabled(active, egui::Button::new("Apply")).clicked() {
                            self.commit_transform();
                        }
                        if ui
                            .add_enabled(active, egui::Button::new("Cancel"))
                            .clicked()
                        {
                            self.cancel_transform();
                        }
                        ui.label("Free Transform - drag handles, Enter commits, Esc cancels");
                    }
                    Tool::Count => {
                        ui.label("Count - click the canvas to drop a marker");
                        if !self.count_marks.is_empty() && ui.button("Clear").clicked() {
                            self.count_marks.clear();
                        }
                    }
                    Tool::Ruler => {
                        ui.label("Ruler - drag on the canvas to measure");
                        if self.ruler.is_some() && ui.button("Clear").clicked() {
                            self.ruler = None;
                        }
                    }
                    Tool::Move => {
                        ui.label("Move - drag a layer on the canvas");
                    }
                    Tool::RectSelect
                    | Tool::EllipseSelect
                    | Tool::Lasso
                    | Tool::PolyLasso
                    | Tool::Pen => {
                        if self.tool == Tool::RectSelect {
                            egui::ComboBox::from_id_salt("marquee_shape")
                                .selected_text(self.marquee_shape.label())
                                .show_ui(ui, |ui| {
                                    for shape in MarqueeShape::ALL {
                                        ui.selectable_value(
                                            &mut self.marquee_shape,
                                            shape,
                                            shape.label(),
                                        );
                                    }
                                });
                        }
                        if self.tool == Tool::Pen {
                            ui.checkbox(&mut self.pen_freeform, "Freeform")
                                .on_hover_text(
                                    "Drag a freehand path; release closes it into a selection",
                                );
                        }
                        ui.label("Drag on the canvas to build a selection");
                    }
                    Tool::Wand | Tool::Quick => {
                        ui.label("Drag to grow the selection - adjust Tolerance above");
                    }
                    Tool::Magnetic => {
                        ui.label("Drag along an edge - adjust Snap radius above");
                    }
                    // Brush-like tools and the gradient are handled by the branches above.
                    _ => {}
                }
            }
        } else {
            // Advanced tool options live on the second page.
            if brush_like {
                ui.label("Flow");
                ui.add(egui::Slider::new(&mut self.brush_flow, 0.0..=100.0));
                ui.separator();
            }
            if self.tool == Tool::MagicErase {
                ui.label("Tolerance");
                ui.add(egui::Slider::new(&mut self.quick_tolerance, 0.0..=255.0));
                ui.checkbox(&mut self.contiguous, "Contiguous");
                ui.label("Drag to grow the selection - adjust Tolerance above");
            }
            if self.tool == Tool::Mixer {
                ui.label("Wet");
                ui.add(egui::Slider::new(&mut self.mixer_wet, 0.0..=100.0));
            }
            if matches!(
                self.tool,
                Tool::Eyedropper
                    | Tool::Clone
                    | Tool::Heal
                    | Tool::Dodge
                    | Tool::Burn
                    | Tool::Sponge
                    | Tool::Blur
                    | Tool::Sharpen
                    | Tool::Smudge
                    | Tool::RedEye
            ) {
                ui.label("Strength");
                ui.add(egui::Slider::new(&mut self.retouch_amount, 1.0..=100.0));
                ui.label("Tone range");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tone_range, ToneRange::Shadows, "Shadows");
                    ui.selectable_value(&mut self.tone_range, ToneRange::Midtones, "Midtones");
                    ui.selectable_value(&mut self.tone_range, ToneRange::Highlights, "Highlights");
                });
            }
            if brush_like {
                egui::ComboBox::from_id_salt("brush_tip")
                    .selected_text(self.brush_tip.label())
                    .show_ui(ui, |ui| {
                        for tip in BrushTipKind::ALL {
                            ui.selectable_value(&mut self.brush_tip, tip, tip.label());
                        }
                    });
                ui.label("Smooth");
                ui.add(egui::Slider::new(&mut self.brush_smooth, 0.0..=90.0));
                ui.checkbox(&mut self.brush_airbrush, "Airbrush")
                    .on_hover_text("Keep depositing while the pointer rests");
                ui.checkbox(&mut self.brush_pressure, "Pressure").on_hover_text(
                        "Use stylus/touch force when the backend reports it; a mouse stays at full pressure",
                    );
                egui::ComboBox::from_id_salt("second_tip")
                    .selected_text(self.brush_dual_tip.label())
                    .show_ui(ui, |ui| {
                        for tip in DualTipKind::ALL {
                            ui.selectable_value(&mut self.brush_dual_tip, tip, tip.label());
                        }
                    });
                ui.add(
                    egui::Slider::new(&mut self.brush_dual_scale, 10.0..=100.0).text("2nd size"),
                );
                if matches!(self.tool, Tool::Brush | Tool::Eraser | Tool::Pencil) {
                    ui.separator();
                    ui.label("Scatter");
                    ui.add(egui::Slider::new(&mut self.brush_scatter, 0.0..=100.0));
                    ui.label("Count");
                    ui.add(egui::Slider::new(&mut self.brush_count, 1.0..=20.0).step_by(1.0));
                } else if self.tool == Tool::SelectionBrush {
                    ui.separator();
                    ui.label("Mode");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.selection_brush_subtract, false, "Add");
                        ui.selectable_value(&mut self.selection_brush_subtract, true, "Subtract");
                    });
                    ui.label("Hold Alt while painting to subtract");
                } else if self.tool == Tool::PatternStamp {
                    ui.separator();
                    egui::ComboBox::from_id_salt("pattern_kind")
                        .selected_text(match self.pattern.kind {
                            FillPatternKind::Checker => "Checker",
                            FillPatternKind::Stripes => "Stripes",
                            FillPatternKind::Dots => "Dots",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.pattern.kind,
                                FillPatternKind::Checker,
                                "Checker",
                            );
                            ui.selectable_value(
                                &mut self.pattern.kind,
                                FillPatternKind::Stripes,
                                "Stripes",
                            );
                            ui.selectable_value(
                                &mut self.pattern.kind,
                                FillPatternKind::Dots,
                                "Dots",
                            );
                        });
                    ui.add(egui::Slider::new(&mut self.pattern.size, 8..=128).text("tile"));
                    ui.color_edit_button_srgb(&mut self.pattern.color_a);
                    ui.color_edit_button_srgb(&mut self.pattern.color_b);
                    ui.add(
                        egui::Slider::new(&mut self.pattern_scale, 0.25..=4.0)
                            .logarithmic(true)
                            .text("scale"),
                    );
                } else if self.tool == Tool::BgErase {
                    ui.separator();
                    ui.label("Tolerance");
                    ui.add(egui::Slider::new(&mut self.bg_tolerance, 0.0..=255.0));
                    ui.checkbox(&mut self.contiguous, "Contiguous")
                            .on_hover_text("On: erase matching pixels under the dab. Off: erase matching pixels across the document.");
                    if ui.button("Reset target").clicked() {
                        self.bg_target = None;
                    }
                } else if self.tool == Tool::ColourReplace {
                    ui.separator();
                    ui.label("Tolerance");
                    ui.add(egui::Slider::new(&mut self.replace_tolerance, 0.0..=255.0));
                    ui.checkbox(&mut self.contiguous, "Contiguous")
                            .on_hover_text("On: replace matching pixels under the dab. Off: replace matching pixels across the document.");
                    if ui.button("Reset target").clicked() {
                        self.replace_target = None;
                    }
                } else if self.tool == Tool::Clone {
                    ui.label("Alt-click on the canvas to set the clone source");
                    ui.checkbox(&mut self.clone_aligned, "Aligned")
                        .on_hover_text("Keep the sampled offset between dabs");
                } else if matches!(self.tool, Tool::Dodge | Tool::Burn) {
                    let mode = if self.tool == Tool::Dodge {
                        &mut self.dodge_mode
                    } else {
                        &mut self.burn_mode
                    };
                    egui::ComboBox::from_id_salt("dodge_burn_mode")
                        .selected_text(match *mode {
                            DodgeBurnMode::Dodge => "Dodge",
                            DodgeBurnMode::Burn => "Burn",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(mode, DodgeBurnMode::Dodge, "Dodge");
                            ui.selectable_value(mode, DodgeBurnMode::Burn, "Burn");
                        });
                } else if self.tool == Tool::Sponge {
                    egui::ComboBox::from_id_salt("sponge_mode")
                        .selected_text(match self.sponge_mode {
                            SpongeMode::Saturate => "Saturate",
                            SpongeMode::Desaturate => "Desaturate",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.sponge_mode,
                                SpongeMode::Saturate,
                                "Saturate",
                            );
                            ui.selectable_value(
                                &mut self.sponge_mode,
                                SpongeMode::Desaturate,
                                "Desaturate",
                            );
                        });
                } else if matches!(self.tool, Tool::Blur | Tool::Sharpen) {
                    let mode = if self.tool == Tool::Blur {
                        &mut self.blur_mode
                    } else {
                        &mut self.sharpen_mode
                    };
                    egui::ComboBox::from_id_salt("focus_mode")
                        .selected_text(mode.label())
                        .show_ui(ui, |ui| {
                            for choice in FocusModeChoice::ALL {
                                ui.selectable_value(mode, choice, choice.label());
                            }
                        });
                } else if self.tool == Tool::Smudge {
                    egui::ComboBox::from_id_salt("smudge_mode")
                        .selected_text(self.smudge_mode.label())
                        .show_ui(ui, |ui| {
                            for choice in FocusModeChoice::ALL {
                                ui.selectable_value(&mut self.smudge_mode, choice, choice.label());
                            }
                        });
                } else if self.tool == Tool::RedEye {
                    ui.label("Mode: Red-eye");
                }
            }
            if self.tool == Tool::Transform {
                ui.label("Skew X");
                ui.add(egui::Slider::new(
                    &mut self.transform_spec.skew_x,
                    -1.0..=1.0,
                ));
                ui.label("Skew Y");
                ui.add(egui::Slider::new(
                    &mut self.transform_spec.skew_y,
                    -1.0..=1.0,
                ));
                ui.separator();
                ui.label("Perspective TL/TR/BR/BL");
                for i in 0..4 {
                    ui.add(
                        egui::Slider::new(&mut self.transform_spec.perspective[i], -0.9..=0.9)
                            .text(format!("P{i}")),
                    );
                }
                ui.separator();
                let mut warp = self.transform_spec.warp.enabled;
                if ui.checkbox(&mut warp, "Warp").clicked() {
                    self.transform_spec.warp.enabled = warp;
                    self.ensure_warp_offsets();
                }
                if warp {
                    let mut grid_i = self.transform_spec.warp.grid as i32;
                    if ui
                        .add(egui::Slider::new(&mut grid_i, 2..=5).text("Grid"))
                        .changed()
                    {
                        self.transform_spec.warp.grid = grid_i as usize;
                        self.ensure_warp_offsets();
                    }
                    for (name, preset) in [
                        ("Bulge", WarpPreset::Bulge),
                        ("Pinch", WarpPreset::Pinch),
                        ("Wave", WarpPreset::Wave),
                    ] {
                        if ui.button(name).clicked() {
                            self.ensure_warp_offsets();
                            let g = self.transform_spec.warp.grid;
                            self.transform_spec.warp.offsets = Self::warp_preset_offsets(g, preset);
                        }
                    }
                    if ui.button("Reset warp").clicked() {
                        self.ensure_warp_offsets();
                        let n = self.transform_spec.warp.offsets.len();
                        self.transform_spec.warp.offsets = vec![[0.0, 0.0]; n];
                    }
                }
                ui.separator();
                let ref_label = if self.transform_ref == [0.5, 0.5] {
                    "Centre"
                } else if self.transform_ref == [0.0, 0.0] {
                    "Top left"
                } else if self.transform_ref == [1.0, 0.0] {
                    "Top right"
                } else if self.transform_ref == [0.0, 1.0] {
                    "Bottom left"
                } else if self.transform_ref == [1.0, 1.0] {
                    "Bottom right"
                } else {
                    "Custom"
                };
                egui::ComboBox::from_id_salt("transform_reference")
                    .selected_text(ref_label)
                    .show_ui(ui, |ui| {
                        for (label, r) in [
                            ("Centre", [0.5, 0.5]),
                            ("Top left", [0.0, 0.0]),
                            ("Top right", [1.0, 0.0]),
                            ("Bottom left", [0.0, 1.0]),
                            ("Bottom right", [1.0, 1.0]),
                        ] {
                            if ui
                                .selectable_label(self.transform_ref == r, label)
                                .clicked()
                            {
                                self.transform_ref = r;
                                self.transform_spec.reference = r;
                            }
                        }
                    });
                ui.label("Ref X");
                ui.add(egui::Slider::new(
                    &mut self.transform_spec.reference[0],
                    0.0..=1.0,
                ));
                ui.label("Ref Y");
                ui.add(egui::Slider::new(
                    &mut self.transform_spec.reference[1],
                    0.0..=1.0,
                ));
            }
            if !brush_like && self.tool != Tool::Transform {
                ui.label("Advanced tool options");
            }
        }
    }

    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self::blank_app();
        app.restore_autosave();
        app
    }

    fn blank_app() -> Self {
        let mut doc = Document::new(1024, 768).expect("default canvas");
        let active = doc.add_background("Background");
        let autosave_path = autosave_path();
        Self {
            text_session: None,
            text_press: None,
            text_fields_now: std::collections::HashSet::new(),
            text_fields_last: std::collections::HashSet::new(),
            last_focused_id: None,
            registered_text_fonts: std::collections::HashSet::new(),
            rot_preview_key: None,
            rot_preview_tex: None,
            rot_preview_size: (0, 0),
            doc,
            active,
            tool: Tool::Brush,
            rail_compact: false,
            layers_height: 260.0,
            toolbar_page: 0,
            brush_size: 24.0,
            brush_hardness: 80.0,
            brush_opacity: 100.0,
            brush_flow: 100.0,
            brush_scatter: 0.0,
            brush_count: 1.0,
            brush_tip: BrushTipKind::Round,
            brush_smooth: 0.0,
            brush_airbrush: false,
            brush_pressure: false,
            brush_dual_tip: DualTipKind::None,
            brush_dual_scale: 100.0,
            brush_settings: BrushSettings {
                // Keep the historical stroke (no extra smoothing) at defaults.
                smoothing: 0.0,
                ..Default::default()
            },
            panel_order: default_panel_order(),
            panel_drag: None,
            panel_hover: None,
            brush_settings_open: false,
            brush_preview_key: None,
            brush_preview_tex: None,
            stylus_pressure: 1.0,
            brush_smooth_pos: None,
            brush_smooth_target: None,
            airbrush_pos: None,
            airbrush_tick: None,
            retouch_amount: 50.0,
            tone_range: ToneRange::Midtones,
            contiguous: true,
            clone_aligned: true,
            clone_offset: None,
            marquee_shape: MarqueeShape::Rect,
            pen_freeform: false,
            ff_points: Vec::new(),
            dodge_mode: DodgeBurnMode::Dodge,
            burn_mode: DodgeBurnMode::Burn,
            sponge_mode: SpongeMode::Desaturate,
            blur_mode: FocusModeChoice::Blur,
            sharpen_mode: FocusModeChoice::Sharpen,
            smudge_mode: FocusModeChoice::Smudge,
            clone_anchor: None,
            quick_tolerance: 32.0,
            quick_last: None,
            poly_points: Vec::new(),
            poly_cursor: None,
            magnetic_points: Vec::new(),
            magnetic_radius: 8.0,
            mixer_wet: 50.0,
            eyedropper_size: 1,
            samples: Vec::new(),
            count_marks: Vec::new(),
            ruler: None,
            notes: Vec::new(),
            note_open: None,
            note_draft: String::new(),
            move_start: None,
            move_snapshot: None,
            move_changed: false,
            pattern: default_fill_pattern(),
            pattern_scale: 1.0,
            replace_target: None,
            replace_tolerance: 32.0,
            bg_target: None,
            bg_tolerance: 24.0,
            patch_start: None,
            color: [32, 32, 32],
            color2: [255, 255, 255],
            gradient_from: None,
            gradient_to: None,
            gradient_radial: false,
            gradient_from_alpha: 100.0,
            gradient_to_alpha: 0.0,
            gradient_angle: 0.0,
            shape_kind: ShapeKind::Rectangle,
            shape_sides: 5.0,
            shape_radius: 16.0,
            shape_stroke_width: 0.0,
            shape_drag: None,
            shape_to: None,
            persp_quad: None,
            persp_drag: None,
            texture: None,
            layer_thumb_cache: HashMap::new(),
            dirty: true,
            last_paint: None,
            paint_prev: None,
            info_pointer: None,
            status: "Ready".into(),
            file: None,
            history: History::default(),
            stroke_before: None,
            mask_edit: false,
            mask_overlay: false,
            drag_layer: None,
            drag_hover: None,
            layer_prop_before: None,
            layer_prop_dirty: false,
            quick_mask: false,
            quick_before: None,
            selection_brush_before: None,
            selection_brush_buffer: None,
            selection_brush_subtract: false,
            adjust_preview_before: None,
            sel_anchor: None,
            sel_current: None,
            lasso: Vec::new(),
            pen_anchors: Vec::new(),
            pen_drag: None,
            crop_rect: None,
            crop_drag: None,
            transform_box: None,
            transform_spec: FullTransformSpec::default(),
            transform_handle: None,
            transform_keep_aspect: false,
            transform_ref: [0.5, 0.5],
            transform_before: None,
            transform_preview_key: None,
            transform_preview_tex: None,
            transform_preview_size: (0, 0),
            transform_committing: false,
            transform_drag_start: None,
            transform_start_spec: FullTransformSpec::default(),
            transform_start_box: [0.0; 4],
            zoom: 1.0,
            pan: egui::Vec2::ZERO,
            fx_open: false,
            fx_shadow: false,
            fx_size: 6.0,
            fx_distance: 6.0,
            fx_angle: 120.0,
            fx_opacity: 70.0,
            fx_color: [0, 0, 0],
            fx_stroke: false,
            fx_stroke_size: 3.0,
            fx_stroke_opacity: 100.0,
            fx_stroke_color: [0, 0, 0],
            fx_glow: false,
            fx_glow_size: 8.0,
            fx_glow_opacity: 75.0,
            fx_glow_color: [255, 220, 80],
            fx_fill: false,
            fx_fill_color: [255, 120, 0],
            fx_fill_opacity: 100.0,
            fx_grad: false,
            fx_grad_color1: [255, 210, 60],
            fx_grad_color2: [30, 90, 220],
            fx_grad_angle: 90.0,
            fx_grad_opacity: 100.0,
            fx_grad_reverse: false,
            fx_inner_shadow: false,
            fx_inner_size: 5.0,
            fx_inner_distance: 5.0,
            fx_inner_angle: 120.0,
            fx_inner_opacity: 75.0,
            fx_inner_color: [0, 0, 0],
            fx_inner_glow: false,
            fx_inner_glow_size: 8.0,
            fx_inner_glow_choke: 0.0,
            fx_inner_glow_opacity: 75.0,
            fx_inner_glow_color: [255, 220, 80],
            fx_bevel: false,
            fx_bevel_size: 5.0,
            fx_bevel_angle: 120.0,
            fx_bevel_down: false,
            fx_bevel_highlight: [255, 255, 255],
            fx_bevel_highlight_opacity: 75.0,
            fx_bevel_shadow: [0, 0, 0],
            fx_bevel_shadow_opacity: 75.0,
            adjust: AdjustUi::blank(AdjustKind::BrightnessContrast),
            select_ui: SelectUi::default(),
            filter_dialog: None,
            fill_dialog: FillLayerDialog::blank([0, 0, 0], default_fill_pattern()),
            filter_index: 0,
            filter_amount: 4.0,
            stack_selected: None,
            autosave: AutosaveScheduler::new(),
            autosave_path,
            clipboard: None,
            resize_open: false,
            resize_canvas: false,
            resize_w: 1024,
            resize_h: 768,
            resize_anchor: 4,
            new_open: false,
            new_preset: 0,
            new_w: 2100,
            new_h: 1500,
            new_white: true,
            tabs: vec![None],
            tab_index: 0,
            doc_name: "Untitled".into(),
            overview_open: false,
            overview_cards: Vec::new(),
            overview_dirty: true,
            overview_epoch: 0,
            text: TextDraft {
                open: false,
                content: String::new(),
                size: 48.0,
                color: [20, 20, 20],
                bold: false,
                italic: false,
                underline: false,
                strike: false,
                font: "Arial".into(),
                align: TextAlign::Left,
                x: 0.0,
                y: 0.0,
                wrap: None,
                editing: None,
                original_lines: None,
                original_content: String::new(),
            },
            runs: TextRunsDraft::default(),
        }
    }

    fn overview_requested(&mut self) {
        self.overview_open = true;
        self.overview_dirty = true;
    }

    fn rebuild_overview(&mut self, ctx: &egui::Context) {
        self.overview_epoch = self.overview_epoch.wrapping_add(1);
        let epoch = self.overview_epoch;
        let mut cards = Vec::with_capacity(self.tabs.len());
        for i in 0..self.tabs.len() {
            let (name, composite, doc_w, doc_h) = if i == self.tab_index {
                (
                    self.doc_name.clone(),
                    self.doc.composite(),
                    self.doc.width,
                    self.doc.height,
                )
            } else {
                let tab = self.tabs[i].as_ref();
                let name = tab
                    .map(|t| t.name.clone())
                    .unwrap_or_else(|| "Untitled".into());
                (
                    name,
                    tab.map(|t| t.doc.composite()).unwrap_or(Err(String::new())),
                    tab.map(|t| t.doc.width).unwrap_or(1),
                    tab.map(|t| t.doc.height).unwrap_or(1),
                )
            };
            let (thumb, tw, th) = composite
                .ok()
                .and_then(|px| thumbnail_rgba(&px, doc_w as usize, doc_h as usize, 320, 200))
                .unwrap_or_else(|| (vec![40, 44, 52, 255], 1, 1));
            let image = egui::ColorImage::from_rgba_unmultiplied([tw, th], &thumb);
            let texture = ctx.load_texture(
                format!("tab-overview-{epoch}-{i}"),
                image,
                egui::TextureOptions::LINEAR,
            );
            cards.push(OverviewCard {
                name,
                size: egui::vec2(tw as f32, th as f32),
                texture,
            });
        }
        self.overview_cards = cards;
        self.overview_dirty = false;
    }

    fn show_tab_overview(&mut self, ctx: &egui::Context) {
        if !self.overview_open {
            return;
        }
        if self.overview_dirty || self.overview_cards.len() != self.tabs.len() {
            self.rebuild_overview(ctx);
        }
        let mut switch_to = None;
        let mut close = None;
        let mut keep_open = true;
        let modal = egui::Modal::new(egui::Id::new("tab_overview")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() * 0.85).clamp(320.0, 1080.0));
            ui.horizontal(|ui| {
                ui.heading("Tab Overview");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        keep_open = false;
                    }
                });
            });
            ui.label(format!(
                "{} open tab{}",
                self.tabs.len(),
                if self.tabs.len() == 1 { "" } else { "s" }
            ));
            ui.separator();
            let width = ui.available_width();
            let cols = ((width / 310.0).floor() as usize).max(1);
            let max_height = (ctx.screen_rect().height() * 0.7).clamp(200.0, 620.0);
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .show(ui, |ui| {
                    egui::Grid::new("tab_overview_grid")
                        .num_columns(cols)
                        .spacing([12.0, 12.0])
                        .show(ui, |ui| {
                            for (i, card) in self.overview_cards.iter().enumerate() {
                                let active = i == self.tab_index;
                                let stroke = if active {
                                    egui::Stroke::new(
                                        2.0_f32,
                                        egui::Color32::from_rgb(90, 160, 255),
                                    )
                                } else {
                                    egui::Stroke::NONE
                                };
                                ui.vertical(|ui| {
                                    egui::Frame::group(ui.style())
                                        .stroke(stroke)
                                        .inner_margin(8.0)
                                        .show(ui, |ui| {
                                            let box_size = egui::vec2(280.0, 200.0);
                                            let fit_scale =
                                                if card.size.x > 0.0 && card.size.y > 0.0 {
                                                    (box_size.x / card.size.x)
                                                        .min(box_size.y / card.size.y)
                                                        .min(1.0)
                                                } else {
                                                    1.0
                                                };
                                            let thumb_size = card.size * fit_scale;
                                            let (box_rect, _) = ui.allocate_exact_size(
                                                box_size,
                                                egui::Sense::hover(),
                                            );
                                            let image_rect = egui::Rect::from_center_size(
                                                box_rect.center(),
                                                thumb_size,
                                            );
                                            let response = ui.put(
                                                image_rect,
                                                egui::Image::new(egui::load::SizedTexture::new(
                                                    card.texture.id(),
                                                    thumb_size,
                                                ))
                                                .sense(egui::Sense::click()),
                                            );
                                            if response.clicked() {
                                                switch_to = Some(i);
                                            }
                                            response.on_hover_text("Open this tab");
                                            let mut label = card.name.clone();
                                            if label.chars().count() > 34 {
                                                label = label.chars().take(33).collect::<String>()
                                                    + "…";
                                            }
                                            ui.horizontal(|ui| {
                                                ui.label(if active {
                                                    format!("{label}  ·  active")
                                                } else {
                                                    label
                                                });
                                                if self.tabs.len() > 1
                                                    && ui
                                                        .small_button("×")
                                                        .on_hover_text("Close tab")
                                                        .clicked()
                                                {
                                                    close = Some(i);
                                                }
                                            });
                                        });
                                });

                                if (i + 1) % cols == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                });
        });
        if modal.should_close() || !keep_open {
            self.overview_open = false;
        }
        if let Some(i) = switch_to {
            self.overview_open = false;
            self.switch_tab(i);
        }
        if let Some(i) = close {
            self.overview_open = false;
            self.close_tab(i);
        }
    }

    fn capture_tab(&mut self) -> TabState {
        self.clear_transform_state();
        let doc = std::mem::replace(&mut self.doc, Document::new(1, 1).expect("placeholder"));
        TabState {
            doc,
            active: self.active,
            history: std::mem::take(&mut self.history),
            file: self.file.take(),
            name: self.doc_name.clone(),
            mask_edit: self.mask_edit,
            stroke_before: self.stroke_before.take(),
            text: self.text.clone(),
            zoom: self.zoom,
            pan: self.pan,
            samples: self.samples.clone(),
            count_marks: self.count_marks.clone(),
            ruler: self.ruler,
            notes: self.notes.clone(),
        }
    }

    fn apply_tab(&mut self, tab: TabState) {
        self.doc = tab.doc;
        self.active = tab.active;
        self.history = tab.history;
        self.file = tab.file;
        self.doc_name = tab.name;
        self.mask_edit = tab.mask_edit;
        self.mask_overlay = false;
        self.drag_layer = None;
        self.drag_hover = None;
        self.layer_prop_before = None;
        self.quick_mask = false;
        self.quick_before = None;
        self.adjust_preview_before = None;
        self.filter_dialog = None;
        self.stack_selected = None;
        self.stroke_before = tab.stroke_before;
        self.text = tab.text;
        self.runs = TextRunsDraft::default();
        self.zoom = tab.zoom;
        self.pan = tab.pan;
        self.samples = tab.samples;
        self.count_marks = tab.count_marks;
        self.ruler = tab.ruler;
        self.notes = tab.notes;
        self.note_open = None;
        self.note_draft.clear();
        self.text.open = false;
        // A canvas text session belongs to one tab; never carry it across.
        self.text_session = None;
        self.text_press = None;
        self.sel_anchor = None;
        self.sel_current = None;
        self.lasso.clear();
        self.pen_anchors.clear();
        self.pen_drag = None;
        self.crop_rect = None;
        self.crop_drag = None;
        self.clear_transform_state();
        self.persp_quad = None;
        self.persp_drag = None;
        self.shape_drag = None;
        self.shape_to = None;
        self.gradient_from = None;
        self.gradient_to = None;
        self.adjust.open = false;
        self.texture = None;
        self.last_paint = None;
        self.dirty = true;
    }

    fn blank_current(&mut self) {
        let mut doc = Document::new(1024, 768).expect("default canvas");
        self.active = doc.add_background("Background");
        self.doc = doc;
        self.history = History::default();
        self.file = None;
        self.doc_name = "Untitled".into();
        self.mask_edit = false;
        self.mask_overlay = false;
        self.drag_layer = None;
        self.drag_hover = None;
        self.layer_prop_before = None;
        self.quick_mask = false;
        self.quick_before = None;
        self.adjust_preview_before = None;
        self.filter_dialog = None;
        self.stack_selected = None;
        self.stroke_before = None;
        self.runs = TextRunsDraft::default();
        self.crop_rect = None;
        self.crop_drag = None;
        self.clear_transform_state();
        self.samples.clear();
        self.count_marks.clear();
        self.ruler = None;
        self.notes.clear();
        self.note_open = None;
        self.note_draft.clear();
        self.persp_quad = None;
        self.persp_drag = None;
        self.shape_drag = None;
        self.shape_to = None;
        self.gradient_from = None;
        self.gradient_to = None;
        // A live canvas session belongs to the document that was just
        // replaced; never carry it into a new tab or document.
        self.text_session = None;
        self.text_press = None;
        self.text = TextDraft {
            open: false,
            content: String::new(),
            size: 48.0,
            color: [20, 20, 20],
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            font: "Arial".into(),
            align: TextAlign::Left,
            x: 0.0,
            y: 0.0,
            wrap: None,
            editing: None,
            original_lines: None,
            original_content: String::new(),
        };
        self.zoom = 1.0;
        self.pan = egui::Vec2::ZERO;
        self.texture = None;
        self.last_paint = None;
        self.dirty = true;
    }

    fn switch_tab(&mut self, index: usize) {
        if index == self.tab_index || index >= self.tabs.len() {
            return;
        }
        self.tabs[self.tab_index] = Some(self.capture_tab());
        let tab = self.tabs[index].take().expect("tab state");
        self.apply_tab(tab);
        self.tab_index = index;
        self.overview_dirty = true;
        self.overview_open = false;
        self.status = format!("Tab: {}", self.doc_name);
    }

    fn add_tab(&mut self) {
        self.tabs[self.tab_index] = Some(self.capture_tab());
        self.tabs.push(None);
        self.tab_index = self.tabs.len() - 1;
        self.blank_current();
        self.doc_name = format!("Untitled {}", self.tab_index + 1);
        self.overview_dirty = true;
        self.overview_open = false;
        self.status = "New tab".into();
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.blank_current();
            self.overview_dirty = true;
            self.status = "New tab".into();
            return;
        }
        if index == self.tab_index {
            self.tabs.remove(index);
            if self.tab_index >= self.tabs.len() {
                self.tab_index = self.tabs.len() - 1;
            }
            let tab = self.tabs[self.tab_index].take().expect("tab state");
            self.apply_tab(tab);
            self.overview_dirty = true;
            self.status = format!("Tab: {}", self.doc_name);
        } else {
            self.tabs.remove(index);
            if index < self.tab_index {
                self.tab_index -= 1;
            }
            self.overview_dirty = true;
        }
    }

    fn tab_label(&self, index: usize) -> String {
        if index == self.tab_index {
            return self.doc_name.clone();
        }
        self.tabs[index]
            .as_ref()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Untitled".into())
    }

    fn restore_autosave(&mut self) {
        let bytes = match std::fs::read(&self.autosave_path) {
            Ok(bytes) => bytes,
            Err(_) => return,
        };
        match decode_autosave_snapshot_v2(&bytes) {
            Ok(Some(snapshot)) => {
                if snapshot.tabs.is_empty() {
                    return;
                }
                let active = snapshot.active.min(snapshot.tabs.len() - 1);
                let mut notes = 0usize;
                let mut states: Vec<Option<TabState>> = Vec::with_capacity(snapshot.tabs.len());
                for tab in snapshot.tabs {
                    notes += tab.warnings.len();
                    let mut doc = tab.restored;
                    let active_layer = doc
                        .all_layers()
                        .last()
                        .copied()
                        .unwrap_or_else(|| doc.add_layer("Layer 1"));
                    states.push(Some(TabState {
                        doc,
                        active: active_layer,
                        history: History::default(),
                        file: None,
                        name: tab.name,
                        mask_edit: false,
                        stroke_before: None,
                        text: TextDraft {
                            open: false,
                            content: String::new(),
                            size: 48.0,
                            color: [20, 20, 20],
                            bold: false,
                            italic: false,
                            underline: false,
                            strike: false,
                            font: "Arial".into(),
                            align: TextAlign::Left,
                            x: 0.0,
                            y: 0.0,
                            wrap: None,
                            editing: None,
                            original_lines: None,
                            original_content: String::new(),
                        },
                        zoom: 1.0,
                        pan: egui::Vec2::ZERO,
                        samples: Vec::new(),
                        count_marks: Vec::new(),
                        ruler: None,
                        notes: Vec::new(),
                    }));
                }
                self.tabs = states;
                self.tab_index = active;
                let tab = self.tabs[active].take().expect("autosave tab");
                let name = tab.name.clone();
                self.apply_tab(tab);
                self.status = if notes == 0 {
                    format!("Recovered autosave: {name}")
                } else {
                    format!("Recovered autosave with {notes} notes")
                };
            }
            Ok(None) => {}
            Err(err) => self.status = err,
        }
    }

    fn save_autosave(&mut self) {
        let now = now_ms();
        let names: Vec<String> = (0..self.tabs.len()).map(|i| self.tab_label(i)).collect();
        let docs: Vec<&Document> = (0..self.tabs.len())
            .map(|i| {
                if i == self.tab_index {
                    &self.doc
                } else {
                    &self.tabs[i].as_ref().expect("inactive tab").doc
                }
            })
            .collect();
        let tab_inputs: Vec<AutosaveTabInput> = names
            .iter()
            .zip(docs.iter())
            .map(|(name, doc)| AutosaveTabInput { name, doc })
            .collect();
        let input = AutosaveSnapshotInput {
            saved_at: now,
            active: self.tab_index,
            tabs: &tab_inputs,
        };
        let path = self.autosave_path.clone();
        let result = encode_autosave_snapshot_v2(&input, |_| {}).and_then(|bytes| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
            }
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, &path)
                .map_err(|e| format!("rename {} -> {}: {e}", tmp.display(), path.display()))
        });
        if let Err(err) = result {
            self.status = format!("Autosave failed: {err}");
        }
    }

    /// Composite the document for display, hiding the layer that the live text
    /// session is editing so its old baked pixels are not ghosted under the
    /// overlay. The layer's visibility is restored immediately.
    fn composite_without_text_session(&mut self) -> Result<Vec<u8>, String> {
        let hidden = self
            .text_session
            .as_ref()
            .and_then(|session| session.layer)
            .and_then(|id| self.doc.find(id).map(|layer| (id, layer.visible)));
        if let Some((id, visible)) = hidden {
            if let Some(layer) = self.doc.find_mut(id) {
                layer.visible = false;
            }
            let composited = self.doc.composite();
            if let Some(layer) = self.doc.find_mut(id) {
                layer.visible = visible;
            }
            return composited;
        }
        self.doc.composite()
    }

    fn refresh_texture(&mut self, ctx: &egui::Context) {
        match self.composite_without_text_session() {
            Ok(mut rgba) => {
                if self.mask_overlay {
                    if let Some(mask) = self
                        .doc
                        .find(self.active)
                        .and_then(|layer| layer.mask.as_ref())
                    {
                        let w = self.doc.width;
                        for y in 0..self.doc.height {
                            for x in 0..w {
                                let Some(px) = mask.pixel(x, y) else { continue };
                                let m = px[0] as f32 / 255.0;
                                if m <= 0.0 {
                                    continue;
                                }
                                let o = ((y * w + x) * 4) as usize;
                                let a = 0.45 * m;
                                rgba[o] = (rgba[o] as f32 * (1.0 - a) + 255.0 * a) as u8;
                                rgba[o + 1] = (rgba[o + 1] as f32 * (1.0 - a)) as u8;
                                rgba[o + 2] = (rgba[o + 2] as f32 * (1.0 - a)) as u8;
                            }
                        }
                    }
                }
                if self.quick_mask {
                    if let Some(selection) = &self.doc.selection {
                        if let Some(bb) = selection.bbox() {
                            let w = self.doc.width;
                            let h = self.doc.height;
                            let x0 = bb.x.max(0);
                            let y0 = bb.y.max(0);
                            let x1 = (bb.x + bb.w).min(w);
                            let y1 = (bb.y + bb.h).min(h);
                            // Rubylith: a translucent red source-over layer on
                            // every pixel the selection does not fully cover.
                            let sa = 140.0f32 / 255.0;
                            for y in y0..y1 {
                                for x in x0..x1 {
                                    if selection.alpha_at(x, y) >= 128 {
                                        continue;
                                    }
                                    let o = ((y * w + x) * 4) as usize;
                                    let da = rgba[o + 3] as f32 / 255.0;
                                    let oa = sa + da * (1.0 - sa);
                                    if oa <= 0.0 {
                                        continue;
                                    }
                                    let mix = |base: u8, top: f32| -> u8 {
                                        ((top * sa + base as f32 * da * (1.0 - sa)) / oa)
                                            .round()
                                            .clamp(0.0, 255.0)
                                            as u8
                                    };
                                    rgba[o] = mix(214, rgba[o] as f32);
                                    rgba[o + 1] = mix(46, rgba[o + 1] as f32);
                                    rgba[o + 2] = mix(62, rgba[o + 2] as f32);
                                    rgba[o + 3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
                                }
                            }
                        }
                    }
                }
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [self.doc.width as usize, self.doc.height as usize],
                    &rgba,
                );
                match &mut self.texture {
                    Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                    None => {
                        self.texture =
                            Some(ctx.load_texture("canvas", image, egui::TextureOptions::LINEAR));
                    }
                }
            }
            Err(err) => self.status = err,
        }
    }

    fn replace_document(&mut self, mut doc: Document) {
        let active = match doc.all_layers().last().copied() {
            Some(id) => id,
            None => doc.add_layer("Layer 1"),
        };
        self.doc = doc;
        self.active = active;
        self.dirty = true;
        self.texture = None;
        self.clear_transform_state();
        self.last_paint = None;
        self.quick_mask = false;
        self.quick_before = None;
        self.adjust_preview_before = None;
        self.filter_dialog = None;
        self.stack_selected = None;
        self.runs = TextRunsDraft::default();
        // The live text session points at a layer of the old document.
        self.text_session = None;
        self.text_press = None;
        self.text.open = false;
    }

    fn tool_label(&self) -> &'static str {
        match self.tool {
            Tool::Brush => "Brush",
            Tool::Eraser => "Eraser",
            Tool::Move => "Move",
            Tool::PatternStamp => "Pattern Stamp",
            Tool::ColourReplace => "Colour Replace",
            Tool::BgErase => "Background Eraser",
            Tool::Patch => "Patch",
            Tool::Fill => "Fill",
            Tool::Gradient => "Gradient",
            Tool::Shape => "Shape",
            Tool::Perspective => "Perspective",
            Tool::Transform => "Free Transform",
            Tool::Eyedropper => "Eyedropper",
            Tool::Clone => "Clone Stamp",
            Tool::Heal => "Heal",
            Tool::Crop => "Crop",
            Tool::Dodge => "Dodge",
            Tool::Burn => "Burn",
            Tool::Sponge => "Sponge",
            Tool::Blur => "Blur",
            Tool::Sharpen => "Sharpen",
            Tool::Smudge => "Smudge",
            Tool::RedEye => "Red Eye",
            Tool::MagicErase => "Magic Eraser",
            Tool::Quick => "Quick Selection",
            Tool::SelectionBrush => "Selection Brush",
            Tool::PolyLasso => "Polygonal Lasso",
            Tool::Magnetic => "Magnetic Lasso",
            Tool::Pencil => "Pencil",
            Tool::Mixer => "Mixer Brush",
            Tool::Sampler => "Colour Sampler",
            Tool::Count => "Count",
            Tool::Ruler => "Ruler",
            Tool::Note => "Note",
            _ => "Edit",
        }
    }

    fn pick_colour(&mut self, x: f32, y: f32) {
        let Ok(rgba) = self.doc.composite() else {
            return;
        };
        if let Some(c) = sample_color(
            &rgba,
            self.doc.width as usize,
            self.doc.height as usize,
            x as i64,
            y as i64,
            self.eyedropper_size,
        ) {
            self.color = [c.r, c.g, c.b];
            self.status = format!("Picked #{:02x}{:02x}{:02x}", c.r, c.g, c.b);
        }
    }

    fn add_sample(&mut self, x: f32, y: f32) {
        let Ok(rgba) = self.doc.composite() else {
            return;
        };
        if let Some(c) = sample_color(
            &rgba,
            self.doc.width as usize,
            self.doc.height as usize,
            x as i64,
            y as i64,
            self.eyedropper_size,
        ) {
            if self.samples.len() == 4 {
                self.samples.remove(0);
            }
            self.samples.push([c.r, c.g, c.b]);
            self.status = format!(
                "Sampler {}: #{:02x}{:02x}{:02x}",
                self.samples.len(),
                c.r,
                c.g,
                c.b
            );
        }
    }

    fn note_near(&self, x: f32, y: f32, scale: f32) -> Option<usize> {
        let r = (10.0 / scale.max(0.01)).powi(2);
        self.notes
            .iter()
            .enumerate()
            .find(|(_, n)| (n.x - x).powi(2) + (n.y - y).powi(2) <= r)
            .map(|(i, _)| i)
    }

    fn open_note_at(&mut self, x: f32, y: f32, scale: f32) {
        let index = self.note_near(x, y, scale).unwrap_or_else(|| {
            self.notes.push(NotePin {
                x,
                y,
                text: String::new(),
            });
            self.notes.len() - 1
        });
        self.note_draft = self.notes[index].text.clone();
        self.note_open = Some(index);
        self.status = format!("Note {}", index + 1);
    }

    fn ruler_text(&self) -> Option<String> {
        let ((ax, ay), (bx, by)) = self.ruler?;
        let dx = bx - ax;
        let dy = by - ay;
        let dist = (dx * dx + dy * dy).sqrt();
        let angle = dy.atan2(dx).to_degrees();
        Some(format!("{dist:.1} px  {angle:.1}°"))
    }

    fn pick_replace_target(&mut self, x: f32, y: f32) {
        let Ok(rgba) = self.doc.composite() else {
            return;
        };
        if let Some(c) = sample_color(
            &rgba,
            self.doc.width as usize,
            self.doc.height as usize,
            x as i64,
            y as i64,
            1,
        ) {
            self.replace_target = Some([c.r, c.g, c.b]);
            self.status = format!(
                "Replace target #{:02x}{:02x}{:02x} — paint with the current colour",
                c.r, c.g, c.b
            );
        }
    }

    fn pick_bg_target(&mut self, x: f32, y: f32) {
        let Ok(rgba) = self.doc.composite() else {
            return;
        };
        if let Some(c) = sample_color(
            &rgba,
            self.doc.width as usize,
            self.doc.height as usize,
            x as i64,
            y as i64,
            1,
        ) {
            self.bg_target = Some([c.r, c.g, c.b]);
            self.status = format!(
                "Background target #{:02x}{:02x}{:02x} — paint to erase",
                c.r, c.g, c.b
            );
        }
    }

    fn apply_patch(&mut self, dx: i64, dy: i64) -> bool {
        let Some(selection) = self.doc.selection.clone() else {
            return false;
        };
        let Some(layer) = self.doc.find_mut(self.active) else {
            return false;
        };
        if layer.kind != LayerKind::Pixel || layer.locked {
            return false;
        }
        let changed = patch_from_offset(&mut layer.grid, Some(&selection), dx, dy).is_some();
        if changed {
            self.dirty = true;
        }
        changed
    }

    fn commit_polygon_selection(&mut self, points: &[[f64; 2]]) {
        let before = self.doc.selection.clone();
        if points.len() < 3 {
            self.poly_points.clear();
            self.poly_cursor = None;
            self.status = "A polygonal selection needs at least three points".into();
            return;
        }
        let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
        if !mask.select_polygon(points, true) {
            self.status = "The polygon enclosed no pixels".into();
        } else {
            self.doc.selection = Some(mask);
            self.push_selection_history("Polygonal select", before);
            self.status = "Polygon closed into a selection".into();
        }
        self.poly_points.clear();
        self.poly_cursor = None;
    }

    fn finish_magnetic_lasso(&mut self) {
        let points = std::mem::take(&mut self.magnetic_points);
        if points.len() < 3 {
            self.status = "Magnetic lasso needs a drag".into();
            return;
        }
        let pts: Vec<guazzo_core::magnetic::Pt> = points
            .iter()
            .map(|p| guazzo_core::magnetic::Pt { x: p[0], y: p[1] })
            .collect();
        let snapped = match self.doc.composite() {
            Ok(rgba) => snap_to_edges(
                &rgba,
                self.doc.width,
                self.doc.height,
                &pts,
                self.magnetic_radius as f64,
            ),
            Err(err) => {
                self.status = err;
                return;
            }
        };
        let snapped: Vec<[f64; 2]> = snapped.iter().map(|p| [p.x, p.y]).collect();
        let before = points.len();
        self.commit_polygon_selection(&snapped);
        if self.doc.selection.is_some() {
            self.status = format!("Magnetic lasso snapped {before} points");
        }
    }

    fn magic_erase(&mut self, x: f32, y: f32) {
        if self.mask_edit {
            self.status = "The Magic Eraser works on pixels, not masks".into();
            return;
        }
        let Some(layer) = self.doc.find(self.active) else {
            return;
        };
        if layer.kind != LayerKind::Pixel || layer.locked {
            self.status = "Magic Eraser needs an unlocked pixel layer".into();
            return;
        }
        let px = match sample_grid(&layer.grid, self.doc.width, self.doc.height) {
            Ok(px) => px,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        let selection = self.doc.selection.clone();
        let tolerance = self.quick_tolerance as i64;
        let (width, height) = (self.doc.width, self.doc.height);
        self.begin_change();
        let Some(layer) = self.doc.find_mut(self.active) else {
            return;
        };
        let changed = erase_region(
            &mut layer.grid,
            &px,
            width,
            height,
            x.floor() as i64,
            y.floor() as i64,
            FloodOptions {
                tolerance: Some(tolerance),
                contiguous: Some(self.contiguous),
                mask: selection.as_ref().map(|m| m as &dyn PixelMask),
            },
            true,
        );
        if changed == 0 {
            self.stroke_before = None;
            self.status = "The Magic Eraser found nothing to erase there".into();
        } else {
            self.dirty = true;
            self.commit_change("Magic Eraser");
            self.status = format!("Magic Eraser removed {changed} pixels");
        }
    }

    fn quick_select_at(&mut self, x: f32, y: f32, subtract: bool) {
        let before = self.doc.selection.clone();
        let Some(layer) = self.doc.find(self.active) else {
            return;
        };
        if layer.kind != LayerKind::Pixel {
            self.status = "Quick Selection needs a pixel layer".into();
            return;
        }
        let px = match sample_grid(&layer.grid, self.doc.width, self.doc.height) {
            Ok(px) => px,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        let Some((region, _)) = magic_wand(
            &px,
            self.doc.width,
            self.doc.height,
            x.round() as i64,
            y.round() as i64,
            RegionOptions {
                tolerance: Some(self.quick_tolerance as i64),
                contiguous: Some(self.contiguous),
            },
            true,
        ) else {
            return;
        };
        let mut merged = self
            .doc
            .selection
            .clone()
            .unwrap_or_else(|| SelectionMask::new(self.doc.width, self.doc.height));
        let Some(bbox) = region.bbox() else {
            return;
        };
        for yy in bbox.y..bbox.y + bbox.h {
            for xx in bbox.x..bbox.x + bbox.w {
                let a = region.alpha_at(xx, yy);
                if a == 0 {
                    continue;
                }
                let prev = merged.alpha_at(xx, yy);
                if subtract {
                    merged.set_alpha(xx, yy, prev.saturating_sub(a));
                } else if a > prev {
                    merged.set_alpha(xx, yy, a);
                }
            }
        }
        if merged.bbox().is_none() {
            self.doc.selection = None;
            self.status = "Quick Selection: empty".into();
        } else {
            self.doc.selection = Some(merged);
            self.status = if subtract {
                "Quick Selection: subtract".into()
            } else {
                "Quick Selection: add".into()
            };
        }
        self.push_selection_history(
            if subtract {
                "Quick Selection subtract"
            } else {
                "Quick Selection"
            },
            before,
        );
    }

    fn move_pixels(&mut self, dx: i64, dy: i64) {
        let Some(snap) = self.move_snapshot.take() else {
            return;
        };
        let selection = self.doc.selection.clone();
        let mask = selection.as_ref().map(|m| m as &dyn PixelMask);
        if let Some(layer) = self.doc.find_mut(self.active) {
            let _ = apply_layer_move(&mut layer.grid, &snap, dx, dy, mask);
            self.dirty = true;
        }
        self.move_snapshot = Some(snap);
    }

    fn paint_mask(&mut self, x: f32, y: f32) {
        if !matches!(self.tool, Tool::Brush | Tool::Eraser) {
            self.status = "Mask editing supports Brush and Eraser".into();
            return;
        }
        let id = self.active;
        let radius = self.brush_size as f64;
        let hardness = (self.brush_hardness as f64 / 100.0).clamp(0.0, 1.0);
        let alpha = (self.brush_opacity as f64 / 100.0) * (self.brush_flow as f64 / 100.0);
        let selection = self.doc.selection.clone();
        let mask = selection.as_ref().map(|m| m as &dyn PixelMask);
        let value = if self.tool == Tool::Eraser {
            255u8
        } else {
            let [r, g, b] = self.color;
            (0.3 * r as f64 + 0.59 * g as f64 + 0.11 * b as f64).round() as u8
        };
        let red = 255 - value;
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        let Some(grid) = layer.mask.as_mut() else {
            self.status = "Add a layer mask first".into();
            return;
        };
        let mut dab = DabOptions::new(x as f64, y as f64, radius, [red, red, red], "normal");
        dab.hardness = hardness;
        dab.alpha = alpha;
        dab.mask = mask;
        let _ = stamp_dab(grid, &dab, None);
        self.dirty = true;
    }

    /// Begin a Selection Brush stroke. Alt is captured once here and held for
    /// the whole stroke (Quick selection re-reads it on every dab, which would
    /// flip a brush mid-stroke).
    fn begin_selection_brush(&mut self, x: f32, y: f32, subtract: bool) {
        self.selection_brush_before = Some(self.doc.selection.clone());
        self.selection_brush_buffer = Some(
            self.doc
                .selection
                .clone()
                .unwrap_or_else(|| SelectionMask::new(self.doc.width, self.doc.height)),
        );
        self.selection_brush_subtract = subtract;
        self.last_paint = None;
        self.paint_selection_brush_dab(x, y);
    }

    /// Stamp one feathered dab into the selection buffer. This only writes
    /// selection alpha; layer pixels are never touched. The hardness band
    /// mirrors `stamp_dab`, so a hard brush selects solidly while a soft
    /// brush feathers its edge.
    fn paint_selection_brush_dab(&mut self, x: f32, y: f32) {
        if self.selection_brush_buffer.is_none() {
            return;
        }
        let radius = self.brush_size as f64;
        let hardness = (self.brush_hardness as f64 / 100.0).clamp(0.0, 1.0);
        let alpha = (self.brush_opacity as f64 / 100.0) * (self.brush_flow as f64 / 100.0);
        let subtract = self.selection_brush_subtract;
        if radius <= 0.0 || alpha <= 0.0 {
            return;
        }
        let inner = (radius * hardness).max(0.001);
        let inner2 = inner * inner;
        let outer2 = radius * radius;
        let band = radius - inner;
        let x1 = (x as f64 - radius).floor() as i64;
        let y1 = (y as f64 - radius).floor() as i64;
        let x2 = (x as f64 + radius).ceil() as i64;
        let y2 = (y as f64 + radius).ceil() as i64;
        let buffer = self
            .selection_brush_buffer
            .as_mut()
            .expect("buffer checked above");
        for gy in y1..=y2 {
            for gx in x1..=x2 {
                let dx = gx as f64 - x as f64;
                let dy = gy as f64 - y as f64;
                let d2 = dx * dx + dy * dy;
                if d2 > outer2 {
                    continue;
                }
                let falloff = if d2 <= inner2 {
                    1.0
                } else if band > 0.0 {
                    let t = 1.0 - (d2.sqrt() - inner) / band;
                    t * t * (3.0 - 2.0 * t)
                } else {
                    0.0
                };
                if falloff <= 0.0 {
                    continue;
                }
                let a = (falloff * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
                if a == 0 {
                    continue;
                }
                let prev = buffer.alpha_at(gx, gy);
                let next = if subtract {
                    prev.saturating_sub(a)
                } else {
                    prev.max(a)
                };
                buffer.set_alpha(gx, gy, next);
            }
        }
    }

    /// Commit a Selection Brush stroke as exactly one selection history entry.
    fn finish_selection_brush(&mut self) {
        let Some(before) = self.selection_brush_before.take() else {
            return;
        };
        let Some(buffer) = self.selection_brush_buffer.take() else {
            return;
        };
        if buffer.bbox().is_none() {
            self.doc.selection = None;
            self.status = "Selection Brush: empty".into();
        } else {
            self.doc.selection = Some(buffer);
            self.status = if self.selection_brush_subtract {
                "Selection Brush: subtract".into()
            } else {
                "Selection Brush: add".into()
            };
        }
        self.push_selection_history("Selection Brush", before);
        self.dirty = true;
        self.selection_brush_subtract = false;
        self.last_paint = None;
    }

    fn toggle_quick_mask(&mut self) {
        if !self.quick_mask {
            self.quick_mask = true;
            self.mask_edit = false;
            self.mask_overlay = false;
            self.drag_layer = None;
            self.drag_hover = None;
            if self.doc.selection.is_none() {
                let (w, h) = (self.doc.width, self.doc.height);
                let mut mask = SelectionMask::new(w, h);
                mask.select_rect(0.0, 0.0, w as f64, h as f64);
                self.doc.selection = Some(mask);
            }
            self.tool = Tool::Brush;
            self.last_paint = None;
            self.quick_before = None;
            self.dirty = true;
            self.status = "Quick Mask — dark protects, light selects".into();
        } else {
            self.quick_mask = false;
            self.quick_before = None;
            if self.doc.selection.as_ref().and_then(|m| m.bbox()).is_none() {
                self.doc.selection = None;
            }
            self.last_paint = None;
            self.dirty = true;
            self.status = "Quick Mask off".into();
        }
    }

    fn begin_quick_mask_stroke(&mut self) {
        if self.quick_before.is_none() {
            self.quick_before = Some(self.doc.selection.clone());
        }
    }

    fn finish_quick_mask_stroke(&mut self) {
        if let Some(before) = self.quick_before.take() {
            self.push_selection_history("Quick Mask", before);
        }
    }

    /// Quick Mask paints the selection itself: dark protects (deselects) and
    /// light selects. Mirrors the original's hard 0/255 dabs; brush opacity
    /// and hardness deliberately do not apply.
    fn paint_quick_mask(&mut self, x: f32, y: f32) {
        if !matches!(self.tool, Tool::Brush | Tool::Eraser) {
            self.status = "Quick Mask edits with the Brush or Eraser".into();
            return;
        }
        let (w, h) = (self.doc.width, self.doc.height);
        if self.doc.selection.is_none() {
            self.doc.selection = Some(SelectionMask::new(w, h));
        }
        // Matches the original: the brush colour decides, not the tool. Dark
        // protects (deselects) and light selects.
        let [r, g, b] = self.color;
        let target = if 0.3 * r as f32 + 0.59 * g as f32 + 0.11 * b as f32 > 127.0 {
            255
        } else {
            0
        };
        let radius = self.brush_size.max(1.0).round() as i64;
        let cx = x.round() as i64;
        let cy = y.round() as i64;
        let Some(selection) = self.doc.selection.as_mut() else {
            return;
        };
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
                let gx = cx + dx;
                let gy = cy + dy;
                if gx < 0 || gy < 0 || gx >= w || gy >= h {
                    continue;
                }
                selection.set_alpha(gx, gy, target);
            }
        }
        self.dirty = true;
        self.status = if target == 0 {
            format!("Quick Mask: protected at {cx}, {cy}")
        } else {
            format!("Quick Mask: selected at {cx}, {cy}")
        };
    }

    fn paint_quick_mask_segment(&mut self, from: (f32, f32), to: (f32, f32)) {
        let dx = to.0 - from.0;
        let dy = to.1 - from.1;
        let dist = (dx * dx + dy * dy).sqrt();
        let step = (self.brush_size * 0.25).max(1.0);
        let steps = (dist / step).ceil() as i32;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            self.paint_quick_mask(from.0 + dx * t, from.1 + dy * t);
        }
    }

    fn paint(&mut self, x: f32, y: f32, from: Option<(f32, f32)>) {
        // First dab of a stroke: a fresh Aligned clone offset.
        if from.is_none() {
            self.clone_offset = None;
        }
        let tool = self.tool;
        if tool == Tool::Eyedropper {
            self.pick_colour(x, y);
            return;
        }
        if self.quick_mask {
            self.paint_quick_mask(x, y);
            return;
        }
        if self.mask_edit {
            self.paint_mask(x, y);
            return;
        }
        let id = self.active;
        let radius = self.brush_size as f64;
        let hardness = (self.brush_hardness as f64 / 100.0).clamp(0.0, 1.0);
        let amount = (self.retouch_amount as f64 / 100.0).clamp(0.0, 1.0);
        let (dw, dh) = (self.doc.width, self.doc.height);
        let selection = self.doc.selection.clone();
        let mask = selection.as_ref().map(|m| m as &dyn PixelMask);
        let color = self.color;
        let clone_anchor = self.clone_anchor;
        let pattern = &self.pattern;
        let pattern_scale = self.pattern_scale as f64;
        let replace_target = self.replace_target;
        let replace_tolerance = self.replace_tolerance as f64;
        let bg_target = self.bg_target;
        let bg_tolerance = self.bg_tolerance as f64;
        let range = self.tone_range;
        let clone_aligned = self.clone_aligned;
        let dodge_mode = self.dodge_mode;
        let burn_mode = self.burn_mode;
        let sponge_mode = self.sponge_mode;
        let blur_mode = self.blur_mode;
        let sharpen_mode = self.sharpen_mode;
        let smudge_mode = self.smudge_mode;
        let settings = self.resolved_brush_settings();
        // Build the grain tile once per paint call; the dab loop borrows it.
        let grain = if settings.texture.on && tool != Tool::Pencil {
            Some(GrainSpec {
                data: grain_texture(settings.texture.grain),
                scale: settings.texture.scale,
                depth: settings.texture.depth,
                invert: settings.texture.invert,
            })
        } else {
            None
        };
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        if layer.kind != LayerKind::Pixel || layer.locked {
            return;
        }
        let grid = &mut layer.grid;
        let dab = |x: f64, y: f64| {
            let mut d = guazzo_core::retouch::RetouchDab::new(x, y, radius, hardness);
            d.mask = mask;
            d
        };
        match tool {
            Tool::Brush | Tool::Eraser | Tool::Pencil => {
                let mut alpha =
                    (self.brush_opacity as f64 / 100.0) * (self.brush_flow as f64 / 100.0);
                let mut dab_radius = radius;
                if self.brush_pressure {
                    // egui reports force only on touch/pen events; a mouse stays at 1.0.
                    dab_radius *= 0.35 + 0.65 * self.stylus_pressure as f64;
                    alpha *= self.stylus_pressure as f64;
                }
                // Dynamics come from the resolved recipe (toolbar sliders plus
                // the Brush panel); default settings reproduce the old stroke.
                let base = DabBase {
                    x: x as f64,
                    y: y as f64,
                    radius: dab_radius,
                    alpha,
                    color,
                    pressure: if self.brush_pressure {
                        self.stylus_pressure as f64
                    } else {
                        1.0
                    },
                    tilt: 0.0,
                    direction: None,
                };
                let seed = x.to_bits() ^ y.to_bits().rotate_left(16);
                for v in scattered_dabs(&settings, &base, seed) {
                    let mut d = DabOptions::new(
                        v.x,
                        v.y,
                        v.radius,
                        v.color,
                        if tool == Tool::Eraser {
                            "clear"
                        } else {
                            "normal"
                        },
                    );
                    d.hardness = hardness;
                    d.hard = tool == Tool::Pencil;
                    d.alpha = v.alpha;
                    d.mask = mask;
                    d.tip = tip_for(self.brush_tip);
                    d.ellipse = (d.tip.is_none() && (v.ratio < 0.999 || v.angle.abs() > 1e-9))
                        .then_some(Stretch {
                            angle: v.angle,
                            ratio: v.ratio,
                        });
                    d.texture = grain.as_ref();
                    d.noise = if tool == Tool::Pencil {
                        0.0
                    } else {
                        settings.noise / 100.0
                    };
                    d.wet_edges = if tool == Tool::Pencil || !settings.wet_edges {
                        0.0
                    } else {
                        1.0
                    };
                    d.dual = if settings.dual.on {
                        dual_tip_for(self.brush_dual_tip)
                    } else {
                        None
                    };
                    d.dual_scale = settings.dual.scale / 100.0;
                    let _ = stamp_dab(grid, &d, None);
                }
            }
            Tool::Mixer => {
                let mut stroke = color;
                if let Some(px) = grid.pixel(x.round() as i64, y.round() as i64) {
                    if px[3] > 0 {
                        stroke =
                            mix_colour([px[0], px[1], px[2]], color, self.mixer_wet as f64 / 100.0);
                    }
                }
                let mut d = DabOptions::new(x as f64, y as f64, radius, stroke, "normal");
                d.hardness = hardness;
                d.alpha = (self.brush_opacity as f64 / 100.0) * (self.brush_flow as f64 / 100.0);
                d.mask = mask;
                let _ = stamp_dab(grid, &d, None);
            }
            Tool::PatternStamp => {
                let mut d = DabOptions::new(x as f64, y as f64, radius, color, "normal");
                d.hardness = hardness;
                d.alpha = (self.brush_opacity as f64 / 100.0) * (self.brush_flow as f64 / 100.0);
                d.pattern = Some(pattern);
                d.pattern_scale = pattern_scale;
                d.mask = mask;
                let _ = stamp_dab(grid, &d, None);
            }
            Tool::ColourReplace => {
                if let Some(target) = replace_target {
                    // Contiguous keeps the local dab. Unchecked widens the
                    // brush to the whole document for matching pixels.
                    let reach = if self.contiguous {
                        radius
                    } else {
                        (dw as f64).hypot(dh as f64).ceil()
                    };
                    let edge = if self.contiguous { hardness } else { 1.0 };
                    let _ = replace_colour_dab(
                        grid,
                        x as f64,
                        y as f64,
                        ReplaceColourOptions {
                            radius: reach,
                            hardness: edge,
                            target,
                            tolerance: replace_tolerance,
                            colour: color,
                            clip: None,
                            mask,
                        },
                    );
                }
            }
            Tool::BgErase => {
                if let Some(target) = bg_target {
                    let reach = if self.contiguous {
                        radius
                    } else {
                        (dw as f64).hypot(dh as f64).ceil()
                    };
                    let edge = if self.contiguous { hardness } else { 1.0 };
                    let _ = background_erase_dab(
                        grid,
                        x as f64,
                        y as f64,
                        BgEraseOptions {
                            radius: reach,
                            hardness: edge,
                            target,
                            tolerance: bg_tolerance,
                            clip: None,
                            mask,
                        },
                    );
                }
            }
            Tool::Clone => {
                let Some((ax, ay)) = clone_anchor else {
                    self.clone_anchor = Some((x, y));
                    self.clone_offset = None;
                    self.status = "Clone source set — paint to copy".into();
                    return;
                };
                let fresh = (
                    ax.round() as i64 - x.round() as i64,
                    ay.round() as i64 - y.round() as i64,
                );
                let offset = if clone_aligned {
                    *self.clone_offset.get_or_insert(fresh)
                } else {
                    fresh
                };
                let _ = clone_dab(
                    grid,
                    CloneOptions {
                        dab: dab(x as f64, y as f64),
                        offset_x: offset.0,
                        offset_y: offset.1,
                        alpha: (self.brush_opacity as f64 / 100.0).clamp(0.0, 1.0),
                    },
                );
            }
            Tool::Heal => {
                let mut hole = SelectionMask::new(dw, dh);
                hole.select_ellipse(
                    x as f64 - radius,
                    y as f64 - radius,
                    radius * 2.0,
                    radius * 2.0,
                );
                let rect = guazzo_core::heal::Rect4 {
                    x: (x - radius as f32).floor() as i64,
                    y: (y - radius as f32).floor() as i64,
                    w: (radius * 2.0).ceil().max(1.0) as i64,
                    h: (radius * 2.0).ceil().max(1.0) as i64,
                };
                let _ = spot_heal(grid, rect, Some(&hole), FillOptions::default());
            }
            Tool::Dodge | Tool::Burn => {
                let _ = dodge_burn_dab(
                    grid,
                    DodgeBurnOptions {
                        dab: dab(x as f64, y as f64),
                        amount,
                        mode: if tool == Tool::Dodge {
                            dodge_mode
                        } else {
                            burn_mode
                        },
                        range,
                    },
                );
            }
            Tool::Sponge => {
                let _ = sponge_dab(
                    grid,
                    SpongeOptions {
                        dab: dab(x as f64, y as f64),
                        amount,
                        mode: sponge_mode,
                        vibrance: false,
                    },
                );
            }
            Tool::Blur | Tool::Sharpen => {
                let mode = if tool == Tool::Blur {
                    blur_mode
                } else {
                    sharpen_mode
                };
                if mode == FocusModeChoice::Smudge {
                    let (fx, fy) = from.unwrap_or((x, y));
                    let _ = smudge_dab(
                        grid,
                        SmudgeOptions {
                            dab: dab(x as f64, y as f64),
                            from_x: fx as f64,
                            from_y: fy as f64,
                            strength: amount,
                        },
                    );
                } else {
                    let _ = focus_dab(
                        grid,
                        FocusOptions {
                            dab: dab(x as f64, y as f64),
                            strength: amount,
                            mode: if mode == FocusModeChoice::Sharpen {
                                FocusMode::Sharpen
                            } else {
                                FocusMode::Blur
                            },
                        },
                    );
                }
            }
            Tool::Smudge => {
                if smudge_mode == FocusModeChoice::Smudge {
                    let (fx, fy) = from.unwrap_or((x, y));
                    let _ = smudge_dab(
                        grid,
                        SmudgeOptions {
                            dab: dab(x as f64, y as f64),
                            from_x: fx as f64,
                            from_y: fy as f64,
                            strength: amount,
                        },
                    );
                } else {
                    let _ = focus_dab(
                        grid,
                        FocusOptions {
                            dab: dab(x as f64, y as f64),
                            strength: amount,
                            mode: if smudge_mode == FocusModeChoice::Sharpen {
                                FocusMode::Sharpen
                            } else {
                                FocusMode::Blur
                            },
                        },
                    );
                }
            }
            Tool::RedEye => {
                let _ = red_eye_dab(
                    grid,
                    RedEyeOptions {
                        dab: dab(x as f64, y as f64),
                        darken: amount,
                    },
                );
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn paint_segment(&mut self, from: (f32, f32), to: (f32, f32)) {
        let p0 = self.paint_prev.unwrap_or(from);
        let dx = to.0 - from.0;
        let dy = to.1 - from.1;
        let dist = (dx * dx + dy * dy).sqrt();
        let settings = self.resolved_brush_settings();
        let percent = settings.tip.spacing / 100.0;
        // Pencil keeps its historical 12% spacing while the panel value is the
        // default 25%; any other spacing is honoured as a percentage.
        let factor = if self.tool == Tool::Pencil && (settings.tip.spacing - 25.0).abs() < 1e-9 {
            0.12
        } else {
            percent as f32
        };
        let spacing = (self.brush_size * factor).max(0.5);
        let steps = (dist / spacing).ceil().max(1.0) as usize;
        let mut prev = from;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let p = Self::catmull_rom(p0, from, to, to, t);
            self.paint(p.0, p.1, Some(prev));
            prev = p;
        }
        self.paint_prev = Some(from);
    }

    fn catmull_rom(
        p0: (f32, f32),
        p1: (f32, f32),
        p2: (f32, f32),
        p3: (f32, f32),
        t: f32,
    ) -> (f32, f32) {
        let t2 = t * t;
        let t3 = t2 * t;
        let x = 0.5
            * ((2.0 * p1.0)
                + (-p0.0 + p2.0) * t
                + (2.0 * p0.0 - 5.0 * p1.0 + 4.0 * p2.0 - p3.0) * t2
                + (-p0.0 + 3.0 * p1.0 - 3.0 * p2.0 + p3.0) * t3);
        let y = 0.5
            * ((2.0 * p1.1)
                + (-p0.1 + p2.1) * t
                + (2.0 * p0.1 - 5.0 * p1.1 + 4.0 * p2.1 - p3.1) * t2
                + (-p0.1 + 3.0 * p1.1 - 3.0 * p2.1 + p3.1) * t3);
        (x, y)
    }

    fn fill(&mut self, x: i64, y: i64) {
        let id = self.active;
        let color = self.color;
        let selection = self.doc.selection.clone();
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        if layer.kind != LayerKind::Pixel || layer.locked {
            return;
        }
        let rgba = Rgba {
            r: color[0],
            g: color[1],
            b: color[2],
            a: ((self.brush_opacity / 100.0) * 255.0).clamp(0.0, 255.0) as u8,
        };
        let opts = FloodOptions {
            tolerance: Some(self.select_ui.tolerance.max(0.0) as i64),
            contiguous: Some(self.contiguous),
            mask: selection
                .as_ref()
                .map(|m| m as &dyn guazzo_core::mask::PixelMask),
        };
        if flood_fill(&mut layer.grid, x, y, rgba, opts).is_some() {
            self.dirty = true;
            self.status = "Filled".into();
        }
    }

    fn apply_perspective_quad(&mut self, quad: Quad) {
        let (w, h) = quad_size(&quad);
        if w < 1 || h < 1 {
            self.status = "Perspective crop is empty".into();
            return;
        }
        match perspective_crop(&self.doc, quad, w, h) {
            Ok(result) => {
                self.persp_quad = None;
                self.doc.selection = None;
                self.replace_document_with_history(result.doc, "Perspective");
                self.status = format!("Perspective crop {} × {}", result.w, result.h);
            }
            Err(err) => self.status = err,
        }
    }

    fn apply_shape(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let id = self.active;
        let color = self.color;
        let kind = self.shape_kind;
        let selection = self.doc.selection.clone();
        let mask = selection.as_ref().map(|m| m as &dyn PixelMask);
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        if layer.kind != LayerKind::Pixel || layer.locked {
            self.status = "Shape needs an unlocked pixel layer".into();
            return;
        }
        let mut spec = ShapeSpec::new(kind, x0 as f64, y0 as f64, x1 as f64, y1 as f64);
        spec.fill = if kind == ShapeKind::Line {
            None
        } else {
            Some(color)
        };
        if kind == ShapeKind::Line {
            spec.stroke = Some(color);
            spec.stroke_width = Some(if self.shape_stroke_width > 0.0 {
                self.shape_stroke_width as f64
            } else {
                3.0
            });
        } else if self.shape_stroke_width > 0.0 {
            spec.stroke = Some(self.color2);
            spec.stroke_width = Some(self.shape_stroke_width as f64);
        }
        spec.radius = if kind == ShapeKind::Rounded {
            Some(self.shape_radius as f64)
        } else {
            None
        };
        spec.sides = Some(self.shape_sides as f64);
        spec.inner_ratio = Some(0.5);
        spec.mask = mask;
        if draw_shape(&mut layer.grid, &spec).is_some() {
            self.status = format!("{} drawn", kind.as_str());
            self.dirty = true;
        }
    }

    /// One resting-pointer deposit: 40 ms cadence, 0.35 x Flow (as in HTML).
    fn tick_airbrush(&mut self, now: Instant) {
        let Some((x, y)) = self.airbrush_pos else {
            return;
        };
        if !matches!(self.tool, Tool::Brush | Tool::Eraser) {
            return;
        }
        if self
            .airbrush_tick
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(40))
        {
            return;
        }
        self.airbrush_tick = Some(now);
        let id = self.active;
        let radius = self.brush_size as f64;
        let hardness = (self.brush_hardness as f64 / 100.0).clamp(0.0, 1.0);
        let alpha = (self.brush_opacity as f64 / 100.0) * (self.brush_flow as f64 / 100.0) * 0.35;
        let selection = self.doc.selection.clone();
        let mask = selection.as_ref().map(|m| m as &dyn PixelMask);
        let color = self.color;
        let tip = tip_for(self.brush_tip);
        let dual = dual_tip_for(self.brush_dual_tip);
        let dual_scale = self.brush_dual_scale as f64 / 100.0;
        let settings = self.resolved_brush_settings();
        let grain = if settings.texture.on {
            Some(GrainSpec {
                data: grain_texture(settings.texture.grain),
                scale: settings.texture.scale,
                depth: settings.texture.depth,
                invert: settings.texture.invert,
            })
        } else {
            None
        };
        if let Some(layer) = self.doc.find_mut(id) {
            if layer.kind != LayerKind::Pixel || layer.locked {
                return;
            }
            let mut d = DabOptions::new(
                x as f64,
                y as f64,
                radius,
                color,
                if self.tool == Tool::Eraser {
                    "clear"
                } else {
                    "normal"
                },
            );
            d.hardness = hardness;
            d.alpha = alpha;
            d.mask = mask;
            d.tip = tip;
            d.dual = dual;
            d.dual_scale = dual_scale;
            // One resting deposit honours texture, noise, wet edges and the
            // tip ellipse. Per-dab shape/scatter/colour dynamics come from
            // dab_variation on moved strokes, not from this tick.
            d.texture = grain.as_ref();
            d.noise = settings.noise / 100.0;
            d.wet_edges = if settings.wet_edges { 1.0 } else { 0.0 };
            d.ellipse = (tip.is_none()
                && (settings.tip.roundness < 99.9 || settings.tip.angle.abs() > 1e-9))
                .then_some(Stretch {
                    angle: settings.tip.angle * std::f64::consts::PI / 180.0,
                    ratio: settings.tip.roundness / 100.0,
                });
            if self.brush_pressure {
                d.radius *= 0.35 + 0.65 * self.stylus_pressure as f64;
                d.alpha *= self.stylus_pressure as f64;
            }
            let _ = stamp_dab(&mut layer.grid, &d, None);
            self.dirty = true;
        }
    }

    /// Close a freehand Pen drag into a selection (HTML pen Freeform mode).
    fn commit_freeform_path(&mut self) {
        let points = std::mem::take(&mut self.ff_points);
        if points.len() < 3 {
            self.status = "Freeform needs a drag".into();
            return;
        }
        let before = self.doc.selection.clone();
        if let Some(mask) = polygon_mask(
            self.doc.width,
            self.doc.height,
            &points,
            PolygonRule::EvenOdd,
        ) {
            self.doc.selection = Some(mask);
            self.push_selection_history("Freeform path", before);
            self.status = "Freeform path closed into a selection".into();
        } else {
            self.status = "Freeform path encloses no pixels".into();
        }
    }

    fn commit_pen_path(&mut self) {
        let before = self.doc.selection.clone();
        if self.pen_anchors.len() < 3 {
            self.status = "Pen needs at least three anchors".into();
            return;
        }
        let points = flatten_path(&self.pen_anchors, true, 12, true);
        let mask = polygon_mask(
            self.doc.width,
            self.doc.height,
            &points,
            PolygonRule::NonZero,
        );
        match mask {
            Some(mask) => {
                self.doc.selection = Some(mask);
                self.push_selection_history("Pen select", before);
                self.pen_anchors.clear();
                self.pen_drag = None;
                self.status = "Pen path closed into a selection".into();
            }
            None => self.status = "Pen path encloses no pixels".into(),
        }
    }

    fn begin_gradient(&mut self, x: f32, y: f32) {
        self.gradient_from = Some((x, y));
        self.gradient_to = Some((x, y));
        self.status = "Gradient: drag to set direction".into();
    }

    fn apply_gradient(&mut self, x: f32, y: f32) {
        let Some((x0, y0)) = self.gradient_from.take() else {
            return;
        };
        self.gradient_to = None;
        let x1 = x;
        let y1 = y;
        let id = self.active;
        let (w, h) = (self.doc.width, self.doc.height);
        let c0 = self.color;
        let c1 = self.color2;
        let ang = self.gradient_angle.to_radians();
        let dx = x1 - x0;
        let dy = y1 - y0;
        let x1 = x0 + dx * ang.cos() - dy * ang.sin();
        let y1 = y0 + dx * ang.sin() + dy * ang.cos();
        let a0 = (self.gradient_from_alpha * 2.55).clamp(0.0, 255.0) as f64;
        let a1 = (self.gradient_to_alpha * 2.55).clamp(0.0, 255.0) as f64;
        let kind = if self.gradient_radial {
            GradientKind::Radial
        } else {
            GradientKind::Linear
        };
        let spec = GradientSpec {
            kind,
            from: GradientStop {
                x: x0 as f64,
                y: y0 as f64,
                c: GradColor {
                    r: c0[0] as f64,
                    g: c0[1] as f64,
                    b: c0[2] as f64,
                    a: a0,
                },
            },
            to: GradientStop {
                x: x1 as f64,
                y: y1 as f64,
                c: GradColor {
                    r: c1[0] as f64,
                    g: c1[1] as f64,
                    b: c1[2] as f64,
                    a: a1,
                },
            },
        };
        let selection = self.doc.selection.clone();
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        if layer.kind != LayerKind::Pixel || layer.locked {
            self.status = "Gradient needs an unlocked pixel layer".into();
            return;
        }
        let mask = selection.as_ref().map(|m| m as &dyn PixelMask);
        fill_gradient(&mut layer.grid, 0.0, 0.0, w as f64, h as f64, &spec, mask);
        self.status = "Gradient applied".into();
        self.dirty = true;
    }

    fn begin_crop(&mut self, x: f32, y: f32) {
        self.crop_drag = Some((x, y));
        self.crop_rect = Some([x, y, 0.0, 0.0]);
        self.status = "Crop: drag a rectangle, Enter applies, Esc cancels".into();
    }

    fn drag_crop(&mut self, x: f32, y: f32) {
        let Some((ax, ay)) = self.crop_drag else {
            return;
        };
        let x0 = ax.min(x).max(0.0).min(self.doc.width as f32);
        let y0 = ay.min(y).max(0.0).min(self.doc.height as f32);
        let x1 = ax.max(x).max(0.0).min(self.doc.width as f32);
        let y1 = ay.max(y).max(0.0).min(self.doc.height as f32);
        self.crop_rect = Some([x0, y0, x1 - x0, y1 - y0]);
    }

    fn finish_crop(&mut self, x: f32, y: f32) {
        self.drag_crop(x, y);
        self.crop_drag = None;
        if let Some([_, _, w, h]) = self.crop_rect {
            if w >= 1.0 && h >= 1.0 {
                self.status = format!("Crop {} × {}", w.round() as i64, h.round() as i64);
            } else {
                self.crop_rect = None;
            }
        }
    }

    fn apply_crop(&mut self) {
        let Some([x, y, w, h]) = self.crop_rect.take() else {
            self.status = "Crop: no rectangle".into();
            return;
        };
        self.crop_drag = None;
        let x = x.round() as i64;
        let y = y.round() as i64;
        let w = w.round() as i64;
        let h = h.round() as i64;
        if w < 1 || h < 1 {
            self.status = "Crop: rectangle is empty".into();
            return;
        }
        match guazzo_core::resize::crop_document(&self.doc, x, y, w, h) {
            Ok(next) => {
                self.doc.selection = None;
                self.replace_document_with_history(next, "Crop");
                self.status = format!("Cropped to {w} × {h}");
            }
            Err(err) => self.status = err,
        }
    }

    fn begin_selection(&mut self, x: f32, y: f32) {
        self.sel_anchor = Some((x, y));
        self.sel_current = Some((x, y));
        self.lasso.clear();
        if self.tool == Tool::Lasso {
            self.lasso.push([x as f64, y as f64]);
        }
    }

    fn drag_selection(&mut self, x: f32, y: f32) {
        self.sel_current = Some((x, y));
        if self.tool == Tool::Lasso {
            if let Some(last) = self.lasso.last() {
                if (last[0] - x as f64).abs() + (last[1] - y as f64).abs() > 2.0 {
                    self.lasso.push([x as f64, y as f64]);
                }
            }
        }
    }

    fn finish_selection(&mut self) {
        let (ax, ay) = match self.sel_anchor.take() {
            Some(p) => p,
            None => return,
        };
        let (cx, cy) = self.sel_current.take().unwrap_or((ax, ay));
        let kind = self.tool;
        let before = self.doc.selection.clone();
        let label = match kind {
            Tool::Wand => "Magic Wand select",
            Tool::RectSelect => "Marquee select",
            Tool::EllipseSelect => "Elliptical select",
            Tool::Lasso => "Lasso select",
            _ => "Selection",
        };
        if kind == Tool::Wand {
            let Some(layer) = self.doc.find(self.active) else {
                return;
            };
            let px = match sample_grid(&layer.grid, self.doc.width, self.doc.height) {
                Ok(px) => px,
                Err(err) => {
                    self.status = err;
                    return;
                }
            };
            let opts = RegionOptions {
                tolerance: Some(self.quick_tolerance as i64),
                contiguous: Some(self.contiguous),
            };
            let sampled = self.doc.composite().ok();
            let source = sampled.as_deref().unwrap_or(&px);
            match magic_wand(
                source,
                self.doc.width,
                self.doc.height,
                ax as i64,
                ay as i64,
                opts,
                true,
            ) {
                Some((mask, _)) => {
                    self.doc.selection = Some(mask);
                    self.push_selection_history(label, before);
                    self.status = "Magic wand".into();
                }
                None => self.status = "Magic wand: nothing selected".into(),
            }
            return;
        }
        let x = ax.min(cx) as f64;
        let y = ay.min(cy) as f64;
        let w = (ax - cx).abs() as f64;
        let h = (ay - cy).abs() as f64;
        let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
        match kind {
            Tool::RectSelect => match self.marquee_shape {
                MarqueeShape::Row => {
                    let py = ay.round().clamp(0.0, self.doc.height as f32 - 1.0) as i64;
                    for gx in 0..self.doc.width {
                        mask.set_alpha(gx, py, 255);
                    }
                }
                MarqueeShape::Column => {
                    let px = ax.round().clamp(0.0, self.doc.width as f32 - 1.0) as i64;
                    for gy in 0..self.doc.height {
                        mask.set_alpha(px, gy, 255);
                    }
                }
                MarqueeShape::Rect => {
                    if w < 1.0 && h < 1.0 {
                        self.doc.selection = None;
                        self.push_selection_history(label, before);
                        return;
                    }
                    mask.select_rect(x, y, w.max(1.0), h.max(1.0));
                }
            },
            Tool::EllipseSelect => {
                if w < 1.0 && h < 1.0 {
                    self.doc.selection = None;
                    self.push_selection_history(label, before);
                    return;
                }
                mask.select_ellipse(x, y, w.max(1.0), h.max(1.0));
            }
            Tool::Lasso => {
                if self.lasso.len() < 3 {
                    self.status = "Lasso: too few points".into();
                    return;
                }
                match polygon_mask(
                    self.doc.width,
                    self.doc.height,
                    &self.lasso,
                    PolygonRule::EvenOdd,
                ) {
                    Some(m) => mask = m,
                    None => {
                        self.status = "Lasso: nothing selected".into();
                        return;
                    }
                }
            }
            _ => return,
        }
        self.doc.selection = Some(mask);
        self.push_selection_history(label, before);
        self.status = "Selection".into();
    }

    fn push_document_snapshot(&mut self, label: &str, before: Document) {
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: label.into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.dirty = true;
    }

    // ---- Full Free Transform ------------------------------------------------

    /// Rebuild the spec from the persistent reference-point setting.
    fn reset_transform_for_spec(&mut self) {
        self.transform_spec = FullTransformSpec {
            reference: self.transform_ref,
            ..FullTransformSpec::default()
        };
    }

    /// Clear every live-transform field. The committed document is untouched.
    fn clear_transform_state(&mut self) {
        self.transform_box = None;
        self.transform_handle = None;
        self.transform_before = None;
        self.transform_drag_start = None;
        self.transform_start_box = [0.0; 4];
        self.transform_committing = false;
        self.transform_preview_key = None;
        self.transform_preview_tex = None;
        self.transform_preview_size = (0, 0);
        self.reset_transform_for_spec();
    }

    /// Reference box for the overlay: the selection bounds when a selection is
    /// active, otherwise the active layer's painted content (tight first).
    fn transform_bounds(&self) -> Option<[f32; 4]> {
        if let Some(bb) = self.doc.selection.as_ref().and_then(|m| m.bbox()) {
            return Some([bb.x as f32, bb.y as f32, bb.w as f32, bb.h as f32]);
        }
        let layer = self.doc.find(self.active)?;
        let bb = content_bounds(&layer.grid)
            .or_else(|| guazzo_core::transform::grid_bbox(&layer.grid))?;
        Some([bb.x as f32, bb.y as f32, bb.w as f32, bb.h as f32])
    }

    fn begin_transform(&mut self) {
        if self.transform_box.is_some() {
            return;
        }
        if !self
            .doc
            .find(self.active)
            .is_some_and(|l| l.kind == LayerKind::Pixel && !l.locked)
        {
            self.status = "Free Transform needs an unlocked pixel layer".into();
            return;
        }
        let Some(bounds) = self.transform_bounds() else {
            self.status = "Free Transform: nothing to transform".into();
            return;
        };
        self.transform_spec.reference = self.transform_ref;
        self.transform_start_spec = self.transform_spec.clone();
        self.transform_before = Some(self.doc.clone());
        self.transform_box = Some(bounds);
        self.transform_handle = None;
        self.transform_drag_start = None;
        self.transform_committing = false;
        self.transform_preview_key = None;
        self.transform_preview_tex = None;
        self.status = "Free Transform: drag handles; Enter/Apply commits, Esc cancels".into();
    }

    fn cancel_transform(&mut self) {
        if self.transform_box.is_none() && self.transform_before.is_none() {
            return;
        }
        if let Some(before) = self.transform_before.take() {
            self.doc = before;
        }
        self.clear_transform_state();
        self.dirty = true;
        self.status = "Free Transform cancelled".into();
    }

    /// Apply a transform to a document. Preview and commit both call this, so
    /// they are byte-identical. Smart objects go through placement; an active
    /// selection gates the edit to the selected pixels; otherwise the whole
    /// active layer is transformed.
    fn apply_full_transform_to_doc(
        doc: &mut Document,
        active: LayerId,
        s: &FullTransformSpec,
    ) -> Result<(), String> {
        if doc.find(active).is_none() {
            return Err("Free Transform: no active layer".into());
        }
        if doc.find(active).is_some_and(|l| l.smart.is_some()) {
            let footprint: Rect = doc
                .find(active)
                .and_then(|l| {
                    content_bounds(&l.grid).or_else(|| guazzo_core::transform::grid_bbox(&l.grid))
                })
                .ok_or_else(|| "Free Transform: the smart object has no footprint".to_string())?;
            let current: SmartPlacement = doc
                .find(active)
                .and_then(|l| l.smart_placement)
                .unwrap_or_default();
            let placement = transform_smart_placement(current, s, footprint);
            let source = doc
                .find(active)
                .and_then(|l| l.smart.clone())
                .ok_or_else(|| "Free Transform: missing smart source".to_string())?;
            // Re-render from the embedded source at its current footprint,
            // then transform that temporary grid. The source bytes are never
            // resampled, so repeating a transform stays lossless.
            let mut rendered = doc.find(active).unwrap().grid.clone();
            render_smart_into_grid(
                &mut rendered,
                &source,
                SmartRect {
                    x: footprint.x as f64,
                    y: footprint.y as f64,
                    w: footprint.w as f64,
                    h: footprint.h as f64,
                },
            );
            transform_grid_full(&mut rendered, s, Some(footprint));
            if let Some(layer) = doc.find_mut(active) {
                layer.grid = rendered;
                layer.smart_placement = Some(placement);
            }
            return Ok(());
        }
        if doc.selection.is_some() {
            let mut selection = doc.selection.take().unwrap();
            let layer = doc.find_mut(active).unwrap();
            let result = transform_selection(layer, &mut selection, s);
            doc.selection = Some(selection);
            return result;
        }
        let layer = doc.find_mut(active).unwrap();
        transform_layer_full(layer, s);
        Ok(())
    }

    fn commit_transform(&mut self) {
        if self.transform_committing || self.transform_box.is_none() {
            return;
        }
        self.transform_committing = true;
        let spec = self.transform_spec.clone();
        let before = self
            .transform_before
            .take()
            .unwrap_or_else(|| self.doc.clone());
        match Self::apply_full_transform_to_doc(&mut self.doc, self.active, &spec) {
            Ok(()) => {
                self.clear_transform_state();
                self.push_document_snapshot("Full Transform", before);
                self.status = "Free Transform applied".into();
            }
            Err(err) => {
                self.doc = before;
                self.clear_transform_state();
                self.status = err;
            }
        }
    }

    fn spec_fields_equal(a: &FullTransformSpec, b: &FullTransformSpec) -> bool {
        let f = |x: f64, y: f64| x.to_bits() == y.to_bits();
        f(a.angle_deg, b.angle_deg)
            && f(a.scale_x, b.scale_x)
            && f(a.scale_y, b.scale_y)
            && f(a.dx, b.dx)
            && f(a.dy, b.dy)
            && f(a.skew_x, b.skew_x)
            && f(a.skew_y, b.skew_y)
            && a.perspective.len() == b.perspective.len()
            && a.perspective
                .iter()
                .zip(b.perspective.iter())
                .all(|(x, y)| f(*x, *y))
            && a.reference.len() == b.reference.len()
            && a.reference
                .iter()
                .zip(b.reference.iter())
                .all(|(x, y)| f(*x, *y))
            && a.warp.enabled == b.warp.enabled
            && a.warp.grid == b.warp.grid
            && a.warp.offsets.len() == b.warp.offsets.len()
            && a.warp
                .offsets
                .iter()
                .zip(b.warp.offsets.iter())
                .all(|(p, q)| f(p[0], q[0]) && f(p[1], q[1]))
    }

    fn refresh_transform_preview(&mut self, ctx: &egui::Context) {
        if self.transform_box.is_none() {
            self.transform_preview_tex = None;
            self.transform_preview_key = None;
            self.transform_preview_size = (0, 0);
            return;
        }
        if self
            .transform_preview_key
            .as_ref()
            .is_some_and(|k| Self::spec_fields_equal(k, &self.transform_spec))
        {
            return;
        }
        let mut preview = self.doc.clone();
        if Self::apply_full_transform_to_doc(&mut preview, self.active, &self.transform_spec)
            .is_err()
        {
            self.transform_preview_tex = None;
            self.transform_preview_key = None;
            self.transform_preview_size = (0, 0);
            return;
        }
        let Ok(rgba) = preview.composite() else {
            self.transform_preview_tex = None;
            self.transform_preview_key = None;
            self.transform_preview_size = (0, 0);
            return;
        };
        let size = [self.doc.width as usize, self.doc.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
        match &mut self.transform_preview_tex {
            Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
            None => {
                self.transform_preview_tex = Some(ctx.load_texture(
                    "full-transform-preview",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.transform_preview_size = (size[0], size[1]);
        self.transform_preview_key = Some(self.transform_spec.clone());
    }

    /// Mirror of the core spec's projective mapping for the overlay only.
    fn transform_corner(box_: [f32; 4], s: &FullTransformSpec, p: [f64; 2]) -> [f64; 2] {
        let rx = box_[0] as f64 + box_[2] as f64 * s.reference[0].clamp(0.0, 1.0);
        let ry = box_[1] as f64 + box_[3] as f64 * s.reference[1].clamp(0.0, 1.0);
        let u0 = p[0] - rx;
        let v0 = p[1] - ry;
        let sx = if s.scale_x.abs() < 1e-9 {
            1e-4
        } else {
            s.scale_x
        };
        let sy = if s.scale_y.abs() < 1e-9 {
            1e-4
        } else {
            s.scale_y
        };
        let u = (u0 + s.skew_x * v0) * sx;
        let v = (v0 + s.skew_y * u0) * sy;
        let rad = s.angle_deg * std::f64::consts::PI / 180.0;
        let (cos, sin) = (rad.cos(), rad.sin());
        [rx + u * cos - v * sin + s.dx, ry + u * sin + v * cos + s.dy]
    }

    fn transform_quad(box_: [f32; 4], s: &FullTransformSpec) -> [[f64; 2]; 4] {
        let (x, y, w, h) = (box_[0], box_[1], box_[2], box_[3]);
        let src = [
            [x as f64, y as f64],
            [(x + w) as f64, y as f64],
            [(x + w) as f64, (y + h) as f64],
            [x as f64, (y + h) as f64],
        ];
        let cx = x as f64 + w as f64 / 2.0;
        let cy = y as f64 + h as f64 / 2.0;
        let mut out = src.map(|p| Self::transform_corner(box_, s, p));
        for (i, p) in out.iter_mut().enumerate() {
            p[0] += (p[0] - cx) * s.perspective[i];
            p[1] += (p[1] - cy) * s.perspective[i];
        }
        out
    }

    /// Screen-space positions of the eleven standard handles. `rotate_offset`
    /// is in document units (callers pass `30.0 / scale`).
    fn transform_handle_points(
        box_: [f32; 4],
        s: &FullTransformSpec,
        rotate_offset: f32,
    ) -> [(TransformHandle, [f64; 2]); 11] {
        let q = Self::transform_quad(box_, s);
        let mid =
            |a: [f64; 2], b: [f64; 2]| -> [f64; 2] { [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5] };
        let top = mid(q[0], q[1]);
        let bottom = mid(q[2], q[3]);
        let reference = Self::transform_corner(
            box_,
            s,
            [
                box_[0] as f64 + box_[2] as f64 * s.reference[0].clamp(0.0, 1.0),
                box_[1] as f64 + box_[3] as f64 * s.reference[1].clamp(0.0, 1.0),
            ],
        );
        [
            (TransformHandle::CornerTL, q[0]),
            (TransformHandle::CornerTR, q[1]),
            (TransformHandle::CornerBR, q[2]),
            (TransformHandle::CornerBL, q[3]),
            (TransformHandle::EdgeTop, top),
            (TransformHandle::EdgeRight, mid(q[1], q[2])),
            (TransformHandle::EdgeBottom, bottom),
            (TransformHandle::EdgeLeft, mid(q[3], q[0])),
            (
                TransformHandle::Rotate,
                [top[0], top[1] - rotate_offset as f64],
            ),
            (TransformHandle::Reference, reference),
            (TransformHandle::Move, mid(mid(q[0], q[1]), mid(q[2], q[3]))),
        ]
    }

    /// Pure hit test, shared by the canvas and the unit tests. Standard
    /// handles win over warp points so corners/edges stay grabbable in Warp mode.
    fn transform_handle_at(
        box_: [f32; 4],
        s: &FullTransformSpec,
        point: (f32, f32),
        radius: f32,
        rotate_offset: f32,
    ) -> Option<TransformHandle> {
        let mut best: Option<(TransformHandle, f64)> = None;
        for (kind, p) in Self::transform_handle_points(box_, s, rotate_offset) {
            let d = ((p[0] - point.0 as f64).powi(2) + (p[1] - point.1 as f64).powi(2)).sqrt();
            if d <= radius as f64 && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((kind, d));
            }
        }
        if best.is_some() {
            return best.map(|(kind, _)| kind);
        }
        if s.warp.enabled && s.warp.grid >= 2 && s.warp.offsets.len() >= s.warp.grid * s.warp.grid {
            let g = s.warp.grid;
            for gy in 0..g {
                for gx in 0..g {
                    let fx = gx as f64 / (g - 1) as f64;
                    let fy = gy as f64 / (g - 1) as f64;
                    let base = Self::transform_corner(
                        box_,
                        s,
                        [
                            box_[0] as f64 + box_[2] as f64 * fx,
                            box_[1] as f64 + box_[3] as f64 * fy,
                        ],
                    );
                    let o = s.warp.offsets[gy * g + gx];
                    let p = [base[0] + o[0], base[1] + o[1]];
                    let d =
                        ((p[0] - point.0 as f64).powi(2) + (p[1] - point.1 as f64).powi(2)).sqrt();
                    if d <= radius as f64 && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((TransformHandle::WarpPoint(gy * g + gx), d));
                    }
                }
            }
        }
        best.map(|(kind, _)| kind)
    }

    /// Scale factors for a corner/edge drag. A corner drives both axes; an
    /// edge drives one; Keep Aspect copies the driven axis onto the other.
    fn transform_scale_for_drag(
        box_: [f32; 4],
        start_spec: &FullTransformSpec,
        handle: TransformHandle,
        start: (f32, f32),
        current: (f32, f32),
        keep_aspect: bool,
    ) -> (f64, f64) {
        let rx = box_[0] as f64 + box_[2] as f64 * start_spec.reference[0].clamp(0.0, 1.0);
        let ry = box_[1] as f64 + box_[3] as f64 * start_spec.reference[1].clamp(0.0, 1.0);
        let ax = start.0 as f64 - rx;
        let ay = start.1 as f64 - ry;
        let bx = current.0 as f64 - rx;
        let by = current.1 as f64 - ry;
        let clamp_scale = |v: f64| v.clamp(0.01, 100.0);
        let mut sx = if ax.abs() > 1e-6 {
            clamp_scale(bx / ax * start_spec.scale_x)
        } else {
            start_spec.scale_x
        };
        let mut sy = if ay.abs() > 1e-6 {
            clamp_scale(by / ay * start_spec.scale_y)
        } else {
            start_spec.scale_y
        };
        match handle {
            TransformHandle::CornerTL
            | TransformHandle::CornerTR
            | TransformHandle::CornerBR
            | TransformHandle::CornerBL => {}
            TransformHandle::EdgeTop | TransformHandle::EdgeBottom => sy = sy.max(0.01),
            TransformHandle::EdgeLeft | TransformHandle::EdgeRight => sx = sx.max(0.01),
            _ => {
                return (start_spec.scale_x, start_spec.scale_y);
            }
        }
        if keep_aspect {
            let uniform = match handle {
                TransformHandle::EdgeTop | TransformHandle::EdgeBottom => sy,
                TransformHandle::EdgeLeft | TransformHandle::EdgeRight => sx,
                _ => sx.max(sy),
            };
            sx = uniform;
            sy = uniform;
        }
        (sx, sy)
    }

    fn ensure_warp_offsets(&mut self) {
        let g = self.transform_spec.warp.grid.clamp(2, 5);
        let n = g * g;
        self.transform_spec.warp.grid = g;
        if self.transform_spec.warp.offsets.len() != n {
            let enabled = self.transform_spec.warp.enabled;
            self.transform_spec.warp = WarpSpec {
                enabled,
                grid: g,
                offsets: vec![[0.0, 0.0]; n],
            };
        }
    }

    fn warp_preset_offsets(grid: usize, preset: WarpPreset) -> Vec<[f64; 2]> {
        let g = grid.clamp(2, 5);
        let mut out = vec![[0.0, 0.0]; g * g];
        for gy in 0..g {
            for gx in 0..g {
                let fx = gx as f64 / (g - 1) as f64 * 2.0 - 1.0;
                let fy = gy as f64 / (g - 1) as f64 * 2.0 - 1.0;
                out[gy * g + gx] = match preset {
                    WarpPreset::Bulge => [fx * 8.0, fy * 8.0],
                    WarpPreset::Pinch => [-fx * 8.0, -fy * 8.0],
                    WarpPreset::Wave => [0.0, (fx * std::f64::consts::PI).sin() * 8.0],
                };
            }
        }
        out
    }

    fn transform_pointer_down(&mut self, x: f32, y: f32, scale: f32) {
        if self.transform_box.is_none() {
            self.begin_transform();
        }
        let Some(box_) = self.transform_box else {
            return;
        };
        let radius = 11.0 / scale.max(0.01);
        let rotate_offset = 30.0 / scale.max(0.01);
        let kind =
            Self::transform_handle_at(box_, &self.transform_spec, (x, y), radius, rotate_offset)
                .unwrap_or(TransformHandle::Move);
        self.transform_handle = Some(kind);
        self.transform_drag_start = Some((x, y));
        self.transform_start_spec = self.transform_spec.clone();
        self.transform_start_box = box_;
        self.status = format!("Free Transform: dragging {kind:?}");
    }

    fn transform_pointer_move(&mut self, x: f32, y: f32) {
        let (Some(box_), Some((sx, sy)), Some(kind)) = (
            self.transform_box,
            self.transform_drag_start,
            self.transform_handle,
        ) else {
            return;
        };
        let start_spec = self.transform_start_spec.clone();
        let dx = x - sx;
        let dy = y - sy;
        match kind {
            TransformHandle::Move => {
                self.transform_spec.dx = start_spec.dx + dx as f64;
                self.transform_spec.dy = start_spec.dy + dy as f64;
            }
            TransformHandle::Rotate => {
                let rx = box_[0] as f64 + box_[2] as f64 * start_spec.reference[0].clamp(0.0, 1.0);
                let ry = box_[1] as f64 + box_[3] as f64 * start_spec.reference[1].clamp(0.0, 1.0);
                let a0 = (sy as f64 - ry).atan2(sx as f64 - rx);
                let a1 = (y as f64 - ry).atan2(x as f64 - rx);
                self.transform_spec.angle_deg = start_spec.angle_deg + (a1 - a0).to_degrees();
            }
            TransformHandle::Reference => {
                let fx = ((x - box_[0]) / box_[2].max(1.0)).clamp(0.0, 1.0) as f64;
                let fy = ((y - box_[1]) / box_[3].max(1.0)).clamp(0.0, 1.0) as f64;
                self.transform_spec.reference = [fx, fy];
                self.transform_ref = [fx, fy];
            }
            TransformHandle::WarpPoint(i) => {
                self.ensure_warp_offsets();
                let base = start_spec
                    .warp
                    .offsets
                    .get(i)
                    .copied()
                    .unwrap_or([0.0, 0.0]);
                if let Some(offset) = self.transform_spec.warp.offsets.get_mut(i) {
                    *offset = [base[0] + dx as f64, base[1] + dy as f64];
                }
            }
            _ => {
                let (sx_scale, sy_scale) = Self::transform_scale_for_drag(
                    box_,
                    &start_spec,
                    kind,
                    (sx, sy),
                    (x, y),
                    self.transform_keep_aspect,
                );
                self.transform_spec.scale_x = sx_scale;
                self.transform_spec.scale_y = sy_scale;
            }
        }
    }

    /// Pointer release ends the active handle drag. The transform stays live
    /// so several handles can be combined into one undo entry; Enter or the
    /// Apply button commits it.
    fn transform_pointer_up(&mut self) {
        self.transform_handle = None;
        self.transform_drag_start = None;
        if self.transform_box.is_some() {
            self.status = "Free Transform: Enter/Apply commits, Esc cancels".into();
        }
    }

    fn commit_layer_property(&mut self, label: &str) {
        if !self.layer_prop_dirty {
            self.layer_prop_before = None;
            return;
        }
        self.layer_prop_dirty = false;
        if let Some(before) = self.layer_prop_before.take() {
            self.push_document_snapshot(label, before);
        }
    }

    fn replace_document_with_history(&mut self, mut next: Document, label: &str) {
        let before = self.doc.clone();
        let active = next
            .all_layers()
            .last()
            .copied()
            .or_else(|| Some(next.add_layer("Layer 1")))
            .unwrap();
        next.revision = self.doc.revision.wrapping_add(1);
        self.doc = next;
        self.active = active;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: label.into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.dirty = true;
        self.status = format!("{label} applied");
    }

    fn rotate_document(&mut self, dir: i32) {
        if dir == 0 {
            match rotate180(&self.doc) {
                Ok(next) => self.replace_document_with_history(next, "Rotate 180°"),
                Err(err) => self.status = err,
            }
            return;
        }
        match rotate90(&self.doc, dir) {
            Ok(next) => self.replace_document_with_history(
                next,
                if dir > 0 {
                    "Rotate 90° CW"
                } else {
                    "Rotate 90° CCW"
                },
            ),
            Err(err) => self.status = err,
        }
    }

    fn flip_document(&mut self, axis: &str) {
        match flip(&self.doc, axis) {
            Ok(next) => self.replace_document_with_history(
                next,
                if axis == "horizontal" {
                    "Flip Horizontal"
                } else {
                    "Flip Vertical"
                },
            ),
            Err(err) => self.status = err,
        }
    }

    fn crop_to_selection(&mut self) {
        let Some(rect) = self.doc.selection.as_ref().and_then(|m| m.bbox()) else {
            self.status = "Crop needs a selection".into();
            return;
        };
        match guazzo_core::resize::crop_document(&self.doc, rect.x, rect.y, rect.w, rect.h) {
            Ok(next) => {
                self.doc.selection = None;
                self.replace_document_with_history(next, "Crop to Selection");
            }
            Err(err) => self.status = err,
        }
    }

    fn trim_document(&mut self) {
        let (w, h) = (self.doc.width, self.doc.height);
        let Ok(pixels) = self.doc.composite() else {
            return;
        };
        match trim_bounds(&pixels, w, h, 0) {
            Some(rect) if rect.w < w || rect.h < h => {
                match guazzo_core::resize::crop_document(&self.doc, rect.x, rect.y, rect.w, rect.h)
                {
                    Ok(next) => {
                        self.doc.selection = None;
                        self.replace_document_with_history(next, "Trim");
                    }
                    Err(err) => self.status = err,
                }
            }
            _ => self.status = "Nothing to trim".into(),
        }
    }

    fn open_resize(&mut self, canvas: bool) {
        self.resize_open = true;
        self.resize_canvas = canvas;
        self.resize_w = self.doc.width as i32;
        self.resize_h = self.doc.height as i32;
        self.status = if canvas {
            "Canvas Size".into()
        } else {
            "Image Size".into()
        };
    }

    fn apply_resize(&mut self) {
        let (w, h) = (self.resize_w.max(1) as i64, self.resize_h.max(1) as i64);
        if w == self.doc.width && h == self.doc.height {
            self.resize_open = false;
            return;
        }
        let ax = (self.resize_anchor % 3) as f64 * 0.5;
        let ay = (self.resize_anchor / 3) as f64 * 0.5;
        let result = if self.resize_canvas {
            guazzo_core::resize::canvas_resize_document(&self.doc, w, h, ax, ay)
        } else {
            guazzo_core::resize::resize_document(&self.doc, w, h)
        };
        match result {
            Ok(next) => {
                let label = if self.resize_canvas {
                    "Canvas Size"
                } else {
                    "Image Size"
                };
                self.replace_document_with_history(next, label);
                self.resize_open = false;
            }
            Err(err) => self.status = err,
        }
    }

    fn add_pixel_layer(&mut self) {
        let id = self.doc.add_layer("Layer");
        self.active = id;
        self.dirty = true;
        self.status = "Layer added".into();
    }

    fn add_adjustment_layer(&mut self, kind: &str) {
        let spec = default_adjust_spec(kind);
        let id = self.doc.add_adjust_layer(spec);
        self.active = id;
        let layer = self.doc.find(id).expect("adjustment layer");
        let parent = self.doc.parent_of(id).flatten();
        let spot = LayerSpot {
            parent,
            index: self.doc.layer_ids_in(parent).len().saturating_sub(1),
        };
        let cmd = layer_add_command(layer, spot);
        self.history.push(cmd);
        self.dirty = true;
        if let Some(k) = AdjustKind::from_id(kind) {
            self.adjust = AdjustUi::blank(k);
            self.adjust.open = true;
        }
        self.status = format!("{} adjustment layer added", kind);
    }

    fn open_fill_dialog(&mut self, kind: FillLayerKind) {
        self.fill_dialog = FillLayerDialog::blank(self.color, self.pattern.clone());
        self.fill_dialog.kind = kind;
        self.fill_dialog.open = true;
    }

    /// Create a live fill layer from the dialog recipe with one undo entry,
    /// mirroring the adjustment-layer handler.
    fn add_fill_layer(&mut self) {
        let (color, gradient, pattern, name) = self.fill_dialog.recipe();
        let id = self.doc.add_fill_layer(color, name, gradient, pattern);
        self.active = id;
        let layer = self.doc.find(id).expect("fill layer");
        let parent = self.doc.parent_of(id).flatten();
        let spot = LayerSpot {
            parent,
            index: self.doc.layer_ids_in(parent).len().saturating_sub(1),
        };
        self.history.push(layer_add_command(layer, spot));
        self.dirty = true;
        self.fill_dialog.open = false;
        self.status = format!("{} added", name);
    }

    fn add_white_background(&mut self) {
        let id = self.doc.add_background("Background");
        self.active = id;
        self.dirty = true;
        self.status = "Background added".into();
    }

    /// Copy the active layer, or the merged stack, into the internal clipboard.
    /// Without a selection the original copies the whole canvas (not the tight
    /// layer content box), and a feathered mask only scales alpha.
    fn copy_pixels(&mut self, merged: bool) -> bool {
        let Some(layer) = self.doc.find(self.active) else {
            return false;
        };
        if !merged {
            if layer.locked {
                self.status = "Layer is locked".into();
                return false;
            }
            if self.mask_edit {
                self.status = "Copy works on pixels — switch the mask chip off first.".into();
                return false;
            }
            if layer.kind != LayerKind::Pixel {
                self.status = "Nothing to copy — rasterize the layer first".into();
                return false;
            }
        }
        let mut r = match &self.doc.selection {
            Some(m) => m.bbox().unwrap_or(guazzo_core::mask::Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            }),
            None => guazzo_core::mask::Rect {
                x: 0,
                y: 0,
                w: self.doc.width,
                h: self.doc.height,
            },
        };
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(self.doc.width);
        let y1 = (r.y + r.h).min(self.doc.height);
        r = guazzo_core::mask::Rect {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0),
            h: (y1 - y0).max(0),
        };
        if r.w == 0 || r.h == 0 {
            self.status = "Nothing to copy".into();
            return false;
        }
        let mut data = vec![0u8; (r.w * r.h * 4) as usize];
        if merged {
            match self.doc.composite_rect(r.x, r.y, r.w, r.h) {
                Ok(buf) => data = buf,
                Err(_) => {
                    self.status = "Copy failed".into();
                    return false;
                }
            }
        } else if layer.grid.read_rect(r.x, r.y, r.w, r.h, &mut data).is_err() {
            self.status = "Copy failed".into();
            return false;
        }
        if let Some(mask) = &self.doc.selection {
            let mut px = 0usize;
            for y in r.y..r.y + r.h {
                for x in r.x..r.x + r.w {
                    let a = mask.alpha_at(x, y) as u32;
                    data[px + 3] = ((data[px + 3] as u32 * a) / 255) as u8;
                    px += 4;
                }
            }
        }
        self.clipboard = Some(ClipImage {
            data,
            w: r.w,
            h: r.h,
        });
        self.status = if merged {
            "Copied merged pixels".into()
        } else {
            format!("Copied {} × {} px", r.w, r.h)
        };
        true
    }

    fn cut_pixels(&mut self) {
        let Some(layer) = self.doc.find(self.active) else {
            return;
        };
        if layer.locked {
            self.status = "Layer is locked".into();
            return;
        }
        if layer.kind != LayerKind::Pixel {
            self.status = "Nothing to cut — rasterize the layer first".into();
            return;
        }
        if layer.smart.is_some() {
            self.status =
                "A smart object keeps its original image — rasterize it before cutting.".into();
            return;
        }
        if layer.text_data.is_some() {
            self.status =
                "Rasterize the type first — a live text layer has no fixed pixels.".into();
            return;
        }
        if self.mask_edit {
            self.status = "Cut works on pixels — switch the mask chip off first.".into();
            return;
        }
        if !self.copy_pixels(false) {
            return;
        }
        self.begin_change();
        if let Some(mask) = self.doc.selection.clone() {
            if let Some(layer) = self.doc.find_mut(self.active) {
                guazzo_core::mask::clear_masked(&mut layer.grid, &mask);
            }
        } else if let Some(layer) = self.doc.find_mut(self.active) {
            layer.grid.clear_allocated();
        }
        self.commit_change("Cut");
        self.dirty = true;
        self.status = "Cut".into();
    }

    fn paste_pixels(&mut self) {
        let Some(clip) = self.clipboard.clone() else {
            self.status = "Clipboard is empty".into();
            return;
        };
        let (dw, dh) = (self.doc.width, self.doc.height);
        let w = clip.w.min(dw);
        let h = clip.h.min(dh);
        if w <= 0 || h <= 0 {
            return;
        }
        let x = (dw - w) >> 1;
        let y = (dh - h) >> 1;
        let sx = ((clip.w - w) >> 1).max(0);
        let sy = ((clip.h - h) >> 1).max(0);
        let mut data = vec![0u8; (w * h * 4) as usize];
        for row in 0..h {
            let src = (((sy + row) * clip.w + sx) * 4) as usize;
            let dst = (row * w * 4) as usize;
            data[dst..dst + (w * 4) as usize]
                .copy_from_slice(&clip.data[src..src + (w * 4) as usize]);
        }
        let name = format!("Pasted {} × {}", clip.w, clip.h);
        let id = self.doc.add_layer(&name);
        if let Some(layer) = self.doc.find_mut(id) {
            let _ = layer.grid.write_rect(x, y, w, h, &data);
        }
        self.active = id;
        let spot = LayerSpot {
            parent: None,
            index: self.doc.layers.len().saturating_sub(1),
        };
        if let Some(layer) = self.doc.find(id).cloned() {
            self.history.push(layer_add_command(&layer, spot));
        }
        self.dirty = true;
        self.status = format!("Pasted as “{name}”");
    }

    fn open_select_modify(&mut self, action: SelectModify) {
        if action != SelectModify::ColorRange && self.doc.selection.is_none() {
            self.status = "Selection needed — draw or Select All first".into();
            return;
        }
        self.select_ui.action = action;
        self.select_ui.amount = action.default_amount();
        self.select_ui.open = true;
    }

    fn active_layer_pixels(&self) -> Vec<u8> {
        let mut px = vec![0u8; (self.doc.width * self.doc.height * 4) as usize];
        if let Some(layer) = self.doc.find(self.active) {
            let _ = layer
                .grid
                .read_rect(0, 0, self.doc.width, self.doc.height, &mut px);
        }
        px
    }

    fn apply_select_modify(&mut self) {
        let action = self.select_ui.action;
        if action == SelectModify::ColorRange {
            let before = self.doc.selection.clone();
            let px = self.active_layer_pixels();
            let next = colour_range_selection(
                &px,
                self.doc.width as usize,
                self.doc.height as usize,
                self.select_ui.colour,
                self.select_ui.tolerance as f64,
            );
            self.doc.selection = Some(next);
            self.push_selection_history(action.label(), before);
            self.select_ui.open = false;
            self.status = action.label().into();
            return;
        }
        let Some(mask) = self.doc.selection.clone() else {
            self.select_ui.open = false;
            return;
        };
        let before = Some(mask.clone());
        let amount = self.select_ui.amount.clamp(1.0, 200.0);
        let px = if matches!(
            action,
            SelectModify::Grow | SelectModify::Similar | SelectModify::Refine
        ) {
            self.active_layer_pixels()
        } else {
            Vec::new()
        };
        let w = self.doc.width as usize;
        let h = self.doc.height as usize;
        let next = match action {
            SelectModify::Expand => selectops::expand_selection(&mask, amount as f64),
            SelectModify::Contract => selectops::contract_selection(&mask, amount as f64),
            SelectModify::Feather => selectops::feather_selection(&mask, amount as f64),
            SelectModify::Smooth => selectops::smooth_selection(&mask, amount as f64),
            SelectModify::Border => selectops::border_selection(&mask, amount as f64),
            SelectModify::Grow => grow_selection(&mask, &px, w, h, self.select_ui.tolerance as f64),
            SelectModify::Similar => {
                similar_selection(&mask, &px, w, h, self.select_ui.tolerance as f64)
            }
            SelectModify::Refine => refine_selection(
                &mask,
                &px,
                self.doc.width,
                self.doc.height,
                RefineOptions {
                    radius: amount as f64,
                    feather: self.select_ui.feather as f64,
                    out_below: self.select_ui.out_below.round().clamp(0.0, 255.0) as u8,
                    in_above: self.select_ui.in_above.round().clamp(0.0, 255.0) as u8,
                },
            ),
            SelectModify::ColorRange => unreachable!(),
        };
        self.doc.selection = Some(next);
        self.push_selection_history(action.label(), before);
        self.select_ui.open = false;
        self.status = action.label().into();
    }

    fn select_all(&mut self) {
        let before = self.doc.selection.clone();
        let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
        mask.select_rect(0.0, 0.0, self.doc.width as f64, self.doc.height as f64);
        self.doc.selection = Some(mask);
        self.push_selection_history("Select All", before);
    }

    fn invert_selection(&mut self) {
        let before = self.doc.selection.clone();
        if let Some(mask) = &mut self.doc.selection {
            mask.invert();
            self.push_selection_history("Inverse selection", before);
            self.status = "Inverted selection".into();
        }
    }

    fn deselect(&mut self) {
        let before = self.doc.selection.clone();
        self.doc.selection = None;
        self.push_selection_history("Deselect", before);
        self.status = "Deselected".into();
    }

    fn delete_selection(&mut self) {
        let Some(selection) = self.doc.selection.clone() else {
            return;
        };
        self.begin_change();
        let id = self.active;
        if let Some(layer) = self.doc.find_mut(id) {
            clear_masked(&mut layer.grid, &selection);
            self.dirty = true;
        }
        self.commit_change("Delete");
    }

    fn open_effects(&mut self) {
        if let Some(layer) = self.doc.find(self.active) {
            if let Some(fx) = &layer.effects {
                if let Some(sh) = fx.drop_shadow.first() {
                    self.fx_shadow = sh.enabled.unwrap_or(true);
                    self.fx_size = sh.size.unwrap_or(6.0) as f32;
                    self.fx_distance = sh.distance.unwrap_or(6.0) as f32;
                    self.fx_angle = sh.angle.unwrap_or(120.0) as f32;
                    self.fx_opacity = (sh.opacity.unwrap_or(0.7) * 100.0) as f32;
                    if let Some(c) = sh.color {
                        self.fx_color = [
                            c.r.clamp(0.0, 255.0) as u8,
                            c.g.clamp(0.0, 255.0) as u8,
                            c.b.clamp(0.0, 255.0) as u8,
                        ];
                    }
                }
                if let Some(stroke) = fx.stroke.first() {
                    self.fx_stroke = stroke.enabled.unwrap_or(true);
                    self.fx_stroke_size = stroke.size.unwrap_or(3.0) as f32;
                    self.fx_stroke_opacity = (stroke.opacity.unwrap_or(1.0) * 100.0) as f32;
                    if let Some(c) = stroke.color {
                        self.fx_stroke_color = [c.r as u8, c.g as u8, c.b as u8];
                    }
                }
                if let Some(glow) = &fx.outer_glow {
                    self.fx_glow = glow.enabled.unwrap_or(true);
                    self.fx_glow_size = glow.size.unwrap_or(8.0) as f32;
                    self.fx_glow_opacity = (glow.opacity.unwrap_or(0.75) * 100.0) as f32;
                    if let Some(c) = glow.color {
                        self.fx_glow_color = [c.r as u8, c.g as u8, c.b as u8];
                    }
                }
                if let Some(fill) = fx.solid_fill.first() {
                    self.fx_fill = fill.enabled.unwrap_or(true);
                    self.fx_fill_opacity = (fill.opacity.unwrap_or(1.0) * 100.0) as f32;
                    if let Some(c) = fill.color {
                        self.fx_fill_color = [c.r as u8, c.g as u8, c.b as u8];
                    }
                }
                if let Some(grad) = fx.gradient_overlay.first() {
                    self.fx_grad = grad.enabled.unwrap_or(true);
                    self.fx_grad_angle = grad.angle.unwrap_or(90.0) as f32;
                    self.fx_grad_opacity = (grad.opacity.unwrap_or(1.0) * 100.0) as f32;
                    self.fx_grad_reverse = grad.reverse;
                    if let Some(c) = grad.color_stops.first().and_then(|s| s.color) {
                        self.fx_grad_color1 = [c.r as u8, c.g as u8, c.b as u8];
                    }
                    if let Some(c) = grad.color_stops.get(1).and_then(|s| s.color) {
                        self.fx_grad_color2 = [c.r as u8, c.g as u8, c.b as u8];
                    }
                }
                if let Some(sh) = fx.inner_shadow.first() {
                    self.fx_inner_shadow = sh.enabled.unwrap_or(true);
                    self.fx_inner_size = sh.size.unwrap_or(5.0) as f32;
                    self.fx_inner_distance = sh.distance.unwrap_or(5.0) as f32;
                    self.fx_inner_angle = sh.angle.unwrap_or(120.0) as f32;
                    self.fx_inner_opacity = (sh.opacity.unwrap_or(0.75) * 100.0) as f32;
                    if let Some(c) = sh.color {
                        self.fx_inner_color = [c.r as u8, c.g as u8, c.b as u8];
                    }
                }
                if let Some(glow) = &fx.inner_glow {
                    self.fx_inner_glow = glow.enabled.unwrap_or(true);
                    self.fx_inner_glow_size = glow.size.unwrap_or(8.0) as f32;
                    self.fx_inner_glow_choke = glow.choke.unwrap_or(0.0) as f32;
                    self.fx_inner_glow_opacity = (glow.opacity.unwrap_or(0.75) * 100.0) as f32;
                    if let Some(c) = glow.color {
                        self.fx_inner_glow_color = [c.r as u8, c.g as u8, c.b as u8];
                    }
                }
                if let Some(bevel) = &fx.bevel {
                    self.fx_bevel = bevel.enabled.unwrap_or(true);
                    self.fx_bevel_size = bevel.size.unwrap_or(5.0) as f32;
                    self.fx_bevel_angle = bevel.angle.unwrap_or(120.0) as f32;
                    self.fx_bevel_down = bevel.direction.as_deref() == Some("down");
                    if let Some(c) = bevel.highlight_color {
                        self.fx_bevel_highlight = [c.r as u8, c.g as u8, c.b as u8];
                    }
                    self.fx_bevel_highlight_opacity =
                        (bevel.highlight_opacity.unwrap_or(0.75) * 100.0) as f32;
                    if let Some(c) = bevel.shadow_color {
                        self.fx_bevel_shadow = [c.r as u8, c.g as u8, c.b as u8];
                    }
                    self.fx_bevel_shadow_opacity =
                        (bevel.shadow_opacity.unwrap_or(0.75) * 100.0) as f32;
                }
            }
        }
        self.fx_open = true;
    }

    fn apply_effects(&mut self) {
        let before = self.doc.clone();
        let colour = |c: [u8; 3]| {
            Some(EffectColour {
                r: c[0] as f64,
                g: c[1] as f64,
                b: c[2] as f64,
            })
        };
        let mut fx = LayerEffects::default();
        if self.fx_shadow {
            fx.drop_shadow.push(EffectShadow {
                enabled: Some(true),
                color: colour(self.fx_color),
                opacity: Some(((self.fx_opacity / 100.0).clamp(0.0, 1.0)) as f64),
                angle: Some(self.fx_angle as f64),
                distance: Some(self.fx_distance as f64),
                size: Some(self.fx_size as f64),
            });
        }
        if self.fx_stroke {
            fx.stroke.push(EffectStroke {
                enabled: Some(true),
                color: colour(self.fx_stroke_color),
                opacity: Some(((self.fx_stroke_opacity / 100.0).clamp(0.0, 1.0)) as f64),
                size: Some(self.fx_stroke_size as f64),
                fill_type: None,
            });
        }
        if self.fx_glow {
            fx.outer_glow = Some(EffectGlow {
                enabled: Some(true),
                color: colour(self.fx_glow_color),
                opacity: Some(((self.fx_glow_opacity / 100.0).clamp(0.0, 1.0)) as f64),
                size: Some(self.fx_glow_size as f64),
                choke: Some(0.0),
            });
        }
        if self.fx_fill {
            fx.solid_fill.push(EffectFill {
                enabled: Some(true),
                color: colour(self.fx_fill_color),
                opacity: Some(((self.fx_fill_opacity / 100.0).clamp(0.0, 1.0)) as f64),
            });
        }
        if self.fx_grad {
            fx.gradient_overlay.push(EffectGradient {
                enabled: Some(true),
                opacity: Some(((self.fx_grad_opacity / 100.0).clamp(0.0, 1.0)) as f64),
                angle: Some(self.fx_grad_angle as f64),
                reverse: self.fx_grad_reverse,
                kind: Some("linear".into()),
                color_stops: vec![
                    EffectGradientStop {
                        color: colour(self.fx_grad_color1),
                        location: Some(0.0),
                    },
                    EffectGradientStop {
                        color: colour(self.fx_grad_color2),
                        location: Some(100.0),
                    },
                ],
                gradient_type: Some("solid".into()),
            });
        }
        if self.fx_inner_shadow {
            fx.inner_shadow.push(EffectShadow {
                enabled: Some(true),
                color: colour(self.fx_inner_color),
                opacity: Some(((self.fx_inner_opacity / 100.0).clamp(0.0, 1.0)) as f64),
                angle: Some(self.fx_inner_angle as f64),
                distance: Some(self.fx_inner_distance as f64),
                size: Some(self.fx_inner_size as f64),
            });
        }
        if self.fx_inner_glow {
            fx.inner_glow = Some(EffectGlow {
                enabled: Some(true),
                color: colour(self.fx_inner_glow_color),
                opacity: Some(((self.fx_inner_glow_opacity / 100.0).clamp(0.0, 1.0)) as f64),
                size: Some(self.fx_inner_glow_size as f64),
                choke: Some(self.fx_inner_glow_choke as f64),
            });
        }
        if self.fx_bevel {
            fx.bevel = Some(EffectBevel {
                enabled: Some(true),
                size: Some(self.fx_bevel_size as f64),
                angle: Some(self.fx_bevel_angle as f64),
                direction: Some(if self.fx_bevel_down { "down" } else { "up" }.into()),
                highlight_color: colour(self.fx_bevel_highlight),
                highlight_opacity: Some(
                    ((self.fx_bevel_highlight_opacity / 100.0).clamp(0.0, 1.0)) as f64,
                ),
                shadow_color: colour(self.fx_bevel_shadow),
                shadow_opacity: Some(
                    ((self.fx_bevel_shadow_opacity / 100.0).clamp(0.0, 1.0)) as f64,
                ),
            });
        }
        let effects = if fx.is_empty() { None } else { Some(fx) };
        if let Some(layer) = self.doc.find_mut(self.active) {
            layer.effects = effects;
        }
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Layer Effects".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.dirty = true;
        self.status = "Layer effects updated".into();
    }

    fn load_lut(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("3D LUT", &["cube"])
            .pick_file()
        else {
            return;
        };
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("LUT")
            .to_string();
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let parsed = LookupTable::parse(&text, &name);
                match parsed.table {
                    Some(table) => {
                        self.status = format!("Loaded LUT {}", table.name);
                        self.adjust.lut = Some(table);
                    }
                    None => {
                        self.status = parsed
                            .error
                            .unwrap_or_else(|| "Could not load that .cube".into());
                    }
                }
            }
            Err(e) => self.status = format!("Could not read the .cube: {e}"),
        }
    }

    fn preview_adjustment_layer(&mut self) {
        let Some(layer) = self.doc.find(self.active) else {
            return;
        };
        if layer.kind != LayerKind::Adjust {
            return;
        }
        let spec = adjustment_spec(&self.adjust);
        if layer.adjust.as_ref() == Some(&spec) {
            return;
        }
        if self.adjust_preview_before.is_none() {
            self.adjust_preview_before = Some(self.doc.clone());
        }
        if let Some(layer) = self.doc.find_mut(self.active) {
            layer.adjust = Some(spec);
        }
        self.dirty = true;
    }

    fn cancel_adjust_preview(&mut self) {
        if let Some(before) = self.adjust_preview_before.take() {
            self.doc = before;
            self.dirty = true;
        }
    }

    fn apply_adjustment(&mut self) {
        let spec = adjustment_spec(&self.adjust);
        if self
            .doc
            .find(self.active)
            .is_some_and(|layer| layer.kind == LayerKind::Adjust)
        {
            let already_matches = self
                .doc
                .find(self.active)
                .is_some_and(|layer| layer.adjust.as_ref() == Some(&spec));
            if already_matches && self.adjust_preview_before.is_none() {
                self.status = "Adjustment layer unchanged".into();
                return;
            }
            let before = self
                .adjust_preview_before
                .take()
                .unwrap_or_else(|| self.doc.clone());
            if let Some(layer) = self.doc.find_mut(self.active) {
                layer.adjust = Some(spec);
            }
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Adjustment".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
            self.dirty = true;
            self.status = "Adjustment layer updated".into();
            return;
        }
        let compiled = compile_adjust(&spec);
        let selection = self.doc.selection.clone();
        let w = self.doc.width;
        let h = self.doc.height;
        self.begin_change();
        let id = self.active;
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        if layer.kind != LayerKind::Pixel || layer.locked {
            self.status = "Adjust: active layer is not editable".into();
            return;
        }
        layer.grid.for_each_tile(|tile, tx, ty| {
            let mut touched = false;
            for yy in 0..256usize {
                for xx in 0..256usize {
                    let dx = tx * 256 + xx as i64;
                    let dy = ty * 256 + yy as i64;
                    if dx >= w || dy >= h {
                        continue;
                    }
                    let ma = selection
                        .as_ref()
                        .map(|m| m.alpha_at(dx, dy))
                        .unwrap_or(255);
                    if ma == 0 {
                        continue;
                    }
                    let i = (yy * 256 + xx) * 4;
                    let [r, g, b] = compiled.apply(
                        tile.data[i] as f64,
                        tile.data[i + 1] as f64,
                        tile.data[i + 2] as f64,
                    );
                    if ma == 255 {
                        tile.data[i] = r;
                        tile.data[i + 1] = g;
                        tile.data[i + 2] = b;
                    } else {
                        let k = ma as f64 / 255.0;
                        tile.data[i] = to_u8_clamped(
                            tile.data[i] as f64 + (r as f64 - tile.data[i] as f64) * k,
                        );
                        tile.data[i + 1] = to_u8_clamped(
                            tile.data[i + 1] as f64 + (g as f64 - tile.data[i + 1] as f64) * k,
                        );
                        tile.data[i + 2] = to_u8_clamped(
                            tile.data[i + 2] as f64 + (b as f64 - tile.data[i + 2] as f64) * k,
                        );
                    }
                    touched = true;
                }
            }
            if touched {
                tile.version = tile.version.wrapping_add(1);
            }
        });
        self.dirty = true;
        self.commit_change("Adjust");
        self.status = "Adjustment applied".into();
    }

    fn apply_filter_spec(&mut self, index: usize, amount: f32) {
        let Some(spec) = FILTER_SPECS.get(index) else {
            return;
        };
        let id = self.active;
        let editable = self
            .doc
            .find(id)
            .is_some_and(|layer| layer.kind == LayerKind::Pixel && !layer.locked);
        if !editable {
            self.status = "Filter: active layer is not editable".into();
            return;
        }

        let selection = self.doc.selection.clone();
        let bbox = selection.as_ref().and_then(|mask| mask.bbox());
        let rect = match bbox {
            Some(r) => F2Rect {
                x: r.x as f64,
                y: r.y as f64,
                w: r.w as f64,
                h: r.h as f64,
            },
            None => F2Rect {
                x: 0.0,
                y: 0.0,
                w: self.doc.width as f64,
                h: self.doc.height as f64,
            },
        };
        let label_value = spec.value_label(amount);
        let suffix = if label_value.is_empty() {
            String::new()
        } else {
            format!(" {label_value}")
        };
        let label = format!(
            "{}{}{}",
            spec.label,
            suffix,
            if selection.is_some() {
                " (selection)"
            } else {
                ""
            }
        );

        self.begin_change();
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        run_filter_op(
            &mut layer.grid,
            rect,
            spec.op,
            amount as f64,
            selection
                .as_ref()
                .map(|m| m as &dyn guazzo_core::mask::PixelMask),
        );
        self.dirty = true;
        self.commit_change(&label);
        self.status = format!("{label} applied");
    }

    // ---- Non-destructive filter stack -------------------------------------

    fn active_filter_target(&self) -> Result<LayerId, &'static str> {
        match self.doc.find(self.active) {
            Some(layer) if layer.kind == LayerKind::Pixel && !layer.locked => Ok(self.active),
            _ => Err("Filter stack needs an unlocked pixel layer"),
        }
    }

    fn add_filter_to_stack(&mut self) {
        let id = match self.active_filter_target() {
            Ok(id) => id,
            Err(err) => {
                self.status = err.into();
                return;
            }
        };
        let index = self.filter_index.min(FILTER_SPECS.len() - 1);
        let Some(spec) = FILTER_SPECS.get(index) else {
            return;
        };
        let Some(recipe) = normalize_recipe(spec.op.id(), self.filter_amount as f64, true) else {
            self.status = "Filter stack: unknown filter".into();
            return;
        };
        if self
            .doc
            .find(id)
            .is_some_and(|l| l.filter_stack.len() >= MAX_FILTER_RECIPES)
        {
            self.status = format!("Filter stack is capped at {MAX_FILTER_RECIPES} steps");
            return;
        }
        let before = self.doc.clone();
        if let Some(layer) = self.doc.find_mut(id) {
            layer.filter_stack.push(recipe);
        }
        self.push_document_snapshot("Add Filter", before);
        self.status = format!("Added {} to filter stack", spec.label);
    }

    fn set_filter_enabled(&mut self, index: usize, enabled: bool) {
        let id = match self.active_filter_target() {
            Ok(id) => id,
            Err(err) => {
                self.status = err.into();
                return;
            }
        };
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        let Some(recipe) = layer.filter_stack.get(index) else {
            return;
        };
        if recipe.enabled == enabled {
            return;
        }
        let before = self.doc.clone();
        if let Some(recipe) = self
            .doc
            .find_mut(id)
            .and_then(|l| l.filter_stack.get_mut(index))
        {
            recipe.enabled = enabled;
        }
        self.push_document_snapshot(
            if enabled {
                "Enable Filter"
            } else {
                "Disable Filter"
            },
            before,
        );
    }

    fn move_filter(&mut self, index: usize, delta: i32) {
        let id = match self.active_filter_target() {
            Ok(id) => id,
            Err(err) => {
                self.status = err.into();
                return;
            }
        };
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        let len = layer.filter_stack.len();
        let target = index as i32 + delta;
        if target < 0 || target >= len as i32 {
            return;
        }
        let before = self.doc.clone();
        if let Some(layer) = self.doc.find_mut(id) {
            layer.filter_stack.swap(index, target as usize);
        }
        self.stack_selected = Some(target as usize);
        self.push_document_snapshot("Reorder Filters", before);
    }

    fn remove_filter(&mut self, index: usize) {
        let id = match self.active_filter_target() {
            Ok(id) => id,
            Err(err) => {
                self.status = err.into();
                return;
            }
        };
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        if index >= layer.filter_stack.len() {
            return;
        }
        let before = self.doc.clone();
        if let Some(layer) = self.doc.find_mut(id) {
            layer.filter_stack.remove(index);
        }
        self.stack_selected = None;
        self.push_document_snapshot("Remove Filter", before);
        self.status = "Filter removed from stack".into();
    }

    fn bake_filters(&mut self) {
        let id = match self.active_filter_target() {
            Ok(id) => id,
            Err(err) => {
                self.status = err.into();
                return;
            }
        };
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        if layer.filter_stack.is_empty() {
            self.status = "Filter stack is empty".into();
            return;
        }
        let stack = layer.filter_stack.clone();
        let before = self.doc.clone();
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        if let Err(err) = guazzo_core::filter_stack::apply_filter_stack(&mut layer.grid, &stack) {
            self.status = err;
            return;
        }
        layer.filter_stack.clear();
        self.stack_selected = None;
        self.push_document_snapshot("Bake Filters", before);
        self.status = "Filters baked into pixels".into();
    }

    fn next_group_name(&self) -> String {
        let used: std::collections::HashSet<&str> = self
            .doc
            .all_layers()
            .into_iter()
            .filter_map(|id| self.doc.find(id).map(|l| l.name.as_str()))
            .collect();
        let mut n = 1usize;
        loop {
            let name = format!("Group {n}");
            if !used.contains(name.as_str()) {
                return name;
            }
            n += 1;
        }
    }

    fn new_group(&mut self) {
        let Some(parent) = self.doc.parent_of(self.active) else {
            return;
        };
        let siblings = self.doc.layer_ids_in(parent);
        let at = siblings
            .iter()
            .position(|&id| id == self.active)
            .map(|i| i + 1)
            .unwrap_or(siblings.len());
        let name = self.next_group_name();
        let mut next = self.doc.clone();
        let id = next.add_group(&name);
        let Some(group) = next.remove_layer_from(None, id) else {
            return;
        };
        if next.insert_layer(parent, group, at as i64).is_err() {
            return;
        }
        self.replace_document_with_history(next, "New Group");
        self.active = id;
        self.status = format!("New group {name}");
    }

    fn group_selected_layer(&mut self) {
        let target = self.active;
        let Some(parent) = self.doc.parent_of(target) else {
            return;
        };
        let siblings = self.doc.layer_ids_in(parent);
        let Some(index) = siblings.iter().position(|&id| id == target) else {
            return;
        };
        let name = self
            .doc
            .find(target)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "Layer".into());
        let group_name = self.next_group_name();
        let mut next = self.doc.clone();
        let Some(layer) = next.remove_layer_from(parent, target) else {
            return;
        };
        let group_id = next.add_group(&group_name);
        let Some(group) = next.remove_layer_from(None, group_id) else {
            return;
        };
        if next.insert_layer(parent, group, index as i64).is_err() {
            return;
        }
        if next.insert_layer(Some(group_id), layer, 0).is_err() {
            return;
        }
        self.replace_document_with_history(next, &format!("Group {name}"));
        self.active = group_id;
        self.status = format!("Grouped {name}");
    }

    fn ungroup_selected_layer(&mut self) {
        let group_id = self.active;
        let Some(group) = self.doc.find(group_id) else {
            return;
        };
        if group.kind != LayerKind::Group {
            self.status = "Select a group to ungroup".into();
            return;
        }
        let name = group.name.clone();
        let children = self.doc.layer_ids_in(Some(group_id));
        let Some(parent) = self.doc.parent_of(group_id) else {
            return;
        };
        let siblings = self.doc.layer_ids_in(parent);
        let Some(index) = siblings.iter().position(|&id| id == group_id) else {
            return;
        };
        let mut next = self.doc.clone();
        for (i, child) in children.iter().enumerate() {
            let Some(layer) = next.remove_layer_from(Some(group_id), *child) else {
                return;
            };
            if next
                .insert_layer(parent, layer, (index + i) as i64)
                .is_err()
            {
                return;
            }
        }
        next.remove_layer_from(parent, group_id);
        let fallback = children
            .first()
            .copied()
            .or(parent)
            .or_else(|| next.all_layers().last().copied())
            .unwrap_or(self.active);
        self.replace_document_with_history(next, &format!("Ungroup {name}"));
        self.active = fallback;
        self.status = format!("Ungrouped {name}");
    }

    fn set_layer_visible(&mut self, id: LayerId, visible: bool) {
        let before = self.doc.clone();
        let name = self
            .doc
            .find(id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "layer".into());
        if let Some(layer) = self.doc.find_mut(id) {
            layer.visible = visible;
        }
        let label = format!("{} {name}", if visible { "Show" } else { "Hide" });
        self.push_document_snapshot(&label, before);
        self.status = label;
    }

    fn set_layer_locked(&mut self, id: LayerId, locked: bool) {
        let before = self.doc.clone();
        let name = self
            .doc
            .find(id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "layer".into());
        if let Some(layer) = self.doc.find_mut(id) {
            layer.locked = locked;
        }
        let label = format!("{} {name}", if locked { "Lock" } else { "Unlock" });
        self.push_document_snapshot(&label, before);
        self.status = label;
    }

    fn set_layer_blend(&mut self, id: LayerId, blend: String) {
        let before = self.doc.clone();
        let old = self
            .doc
            .find(id)
            .map(|l| l.blend_mode.clone())
            .unwrap_or_default();
        if old == blend {
            return;
        }
        if let Some(layer) = self.doc.find_mut(id) {
            layer.blend_mode = blend.clone();
        }
        self.push_document_snapshot(&format!("Blend {old} → {blend}"), before);
        self.status = format!("Blend {old} → {blend}");
    }

    fn move_layer(&mut self, delta: i64) {
        let id = self.active;
        let Some(parent) = self.doc.parent_of(id) else {
            return;
        };
        let siblings = self.doc.layer_ids_in(parent);
        let Some(index) = siblings.iter().position(|&x| x == id) else {
            return;
        };
        let to = index as i64 + delta;
        if to < 0 || to >= siblings.len() as i64 {
            return;
        }
        let before = self.doc.clone();
        if self
            .doc
            .move_layer_to(parent, id, index as i64, parent, to)
            .is_ok()
        {
            let label = if delta > 0 {
                "Raise Layer"
            } else {
                "Lower Layer"
            };
            self.push_document_snapshot(label, before);
        }
    }

    fn relocate_layer(
        &mut self,
        id: LayerId,
        to_parent: Option<LayerId>,
        mut at: usize,
    ) -> Result<(), String> {
        let from_parent = self.doc.parent_of(id).flatten();
        let from_index = self
            .doc
            .layer_ids_in(from_parent)
            .iter()
            .position(|&x| x == id)
            .ok_or_else(|| "Layer is no longer in the document".to_string())?;
        if from_parent == to_parent && from_index < at {
            at -= 1;
        }
        let layer = self
            .doc
            .remove_layer_from(from_parent, id)
            .ok_or_else(|| "Layer is no longer in the document".to_string())?;
        self.doc.insert_layer(to_parent, layer, at as i64)?;
        Ok(())
    }

    fn finish_layer_drag(&mut self) {
        let Some(drag) = self.drag_layer.take() else {
            return;
        };
        let Some(target) = self.drag_hover.take() else {
            return;
        };
        if drag == target {
            return;
        }
        if self.group_contains(drag, target) {
            self.status = "Cannot move a group into itself".into();
            return;
        }
        let target_is_group = self
            .doc
            .find(target)
            .is_some_and(|l| l.kind == LayerKind::Group);
        let (parent, at, label) = if target_is_group {
            let name = self
                .doc
                .find(target)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| "group".into());
            (
                Some(target),
                self.doc.layer_ids_in(Some(target)).len(),
                format!("Move Into {name}"),
            )
        } else {
            let parent = self.doc.parent_of(target).flatten();
            let index = self
                .doc
                .layer_ids_in(parent)
                .iter()
                .position(|&x| x == target)
                .unwrap_or(0);
            (parent, index + 1, "Reorder Layer".to_string())
        };
        let before = self.doc.clone();
        match self.relocate_layer(drag, parent, at) {
            Ok(()) => {
                self.active = drag;
                self.push_document_snapshot(&label, before);
                self.status = if target_is_group {
                    label
                } else {
                    "Layer reordered".into()
                };
            }
            Err(message) => self.status = message,
        }
    }

    fn group_contains(&self, ancestor: LayerId, node: LayerId) -> bool {
        let mut at = Some(node);
        while let Some(current) = at {
            if current == ancestor {
                return true;
            }
            at = self.doc.parent_of(current).flatten();
        }
        false
    }

    fn move_layer_into_group(&mut self, group_id: LayerId) {
        let id = self.active;
        let Some(parent) = self.doc.parent_of(id) else {
            return;
        };
        if self.doc.find(group_id).map(|g| g.kind) != Some(LayerKind::Group) {
            return;
        }
        if self.group_contains(id, group_id) {
            self.status = "Cannot move a group into itself".into();
            return;
        }
        let siblings = self.doc.layer_ids_in(parent);
        let Some(index) = siblings.iter().position(|&x| x == id) else {
            return;
        };
        let at = self.doc.layer_ids_in(Some(group_id)).len() as i64;
        let before = self.doc.clone();
        if self
            .doc
            .move_layer_to(parent, id, index as i64, Some(group_id), at)
            .is_ok()
        {
            let name = self
                .doc
                .find(group_id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| "group".into());
            self.push_document_snapshot(&format!("Move Into {name}"), before);
            self.status = format!("Moved layer into {name}");
        }
    }

    fn move_layer_out_of_group(&mut self) {
        let id = self.active;
        let Some(Some(parent)) = self.doc.parent_of(id) else {
            return;
        };
        let Some(index) = self
            .doc
            .layer_ids_in(Some(parent))
            .iter()
            .position(|&x| x == id)
        else {
            return;
        };
        let before = self.doc.clone();
        if self
            .doc
            .move_layer_to(Some(parent), id, index as i64, None, i64::MAX)
            .is_ok()
        {
            self.push_document_snapshot("Move Out of Group", before);
            self.status = "Moved layer out of its group".into();
        }
    }

    fn add_layer_mask(&mut self, from_selection: bool) {
        let id = self.active;
        let (w, h) = (self.doc.width, self.doc.height);
        if self.doc.find(id).is_none() {
            return;
        }
        if self.doc.find(id).is_some_and(|l| l.mask.is_some()) {
            self.status = "Layer already has a mask".into();
            return;
        }
        let selected = self.doc.selection.clone();
        if from_selection && selected.is_none() {
            self.status = "No selection to turn into a mask".into();
            return;
        }
        let Some(grid) = self.doc.attach_mask(id) else {
            self.status = "Could not add a mask".into();
            return;
        };
        if from_selection {
            let Some(sel) = selected.as_ref() else {
                self.status = "No selection to turn into a mask".into();
                return;
            };
            let mut data = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let red = 255 - sel.alpha_at(x, y);
                    let o = ((y * w + x) * 4) as usize;
                    data[o] = red;
                    data[o + 1] = red;
                    data[o + 2] = red;
                    data[o + 3] = 255;
                }
            }
            let _ = grid.write_rect(0, 0, w, h, &data);
        }
        self.mask_edit = true;
        self.status = "Layer mask added — paint to hide, eraser to reveal".into();
        self.dirty = true;
    }

    fn delete_layer_mask(&mut self) {
        let id = self.active;
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        if layer.mask.take().is_some() {
            self.mask_edit = false;
            self.status = "Layer mask deleted".into();
            self.dirty = true;
        }
    }

    fn apply_layer_mask(&mut self) {
        let id = self.active;
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        if layer.kind != LayerKind::Pixel {
            self.status = "Only a pixel layer's mask can be applied".into();
            return;
        }
        if layer.mask.is_none() {
            self.status = "Layer has no mask to apply".into();
            return;
        }
        let before = self.doc.clone();
        if let Err(err) = self.doc.bake_layer_mask(id) {
            self.status = err;
            return;
        }
        self.mask_edit = false;
        self.push_document_snapshot("Apply Layer Mask", before);
        self.status = "Layer mask applied".into();
    }

    fn duplicate_layer(&mut self) {
        let id = self.active;
        let before = self.doc.clone();
        match self.doc.duplicate_layer(id) {
            Ok(copy) => {
                self.push_document_snapshot("Duplicate Layer", before);
                self.active = copy;
                self.status = "Layer duplicated".into();
            }
            Err(err) => self.status = err,
        }
    }

    fn convert_to_smart_object(&mut self) {
        let id = self.active;
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        if layer.kind != LayerKind::Pixel {
            self.status = "Only a pixel layer can become a smart object".into();
            return;
        }
        if layer.smart.is_some() {
            self.status = "This layer is already a smart object".into();
            return;
        }
        if layer.text_data.is_some() {
            self.status = "Rasterize the type first — a live text layer has no fixed pixels".into();
            return;
        }
        let Some(source) = smart_source_from_grid(&layer.grid) else {
            self.status = "Nothing to convert — this layer has no pixels".into();
            return;
        };
        let before = self.doc.clone();
        let name = layer.name.clone();
        if let Some(layer) = self.doc.find_mut(id) {
            layer.smart = Some(source);
        }
        self.push_document_snapshot(&format!("Convert to Smart Object — {name}"), before);
        self.status = "Smart object".into();
    }

    fn rasterize_smart_object(&mut self) {
        let id = self.active;
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        if layer.smart.is_none() {
            self.status = "This layer is not a smart object".into();
            return;
        }
        let before = self.doc.clone();
        let name = layer.name.clone();
        if let Some(layer) = self.doc.find_mut(id) {
            layer.smart = None;
        }
        self.push_document_snapshot(&format!("Rasterize Smart Object — {name}"), before);
        self.status = format!("“{name}” is now ordinary pixels");
    }

    fn replace_smart_contents(&mut self) {
        let id = self.active;
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        if layer.smart.is_none() {
            self.status = "Convert the layer to a smart object first".into();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Image",
                &["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff"],
            )
            .pick_file()
        else {
            return;
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.status = format!("Could not read the image: {err}");
                return;
            }
        };
        let decoded = match decode_image(&bytes) {
            Ok(img) => img,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        let source = SmartSource {
            width: decoded.width as i64,
            height: decoded.height as i64,
            data: decoded.rgba,
        };
        let Some(bbox) =
            content_bounds(&layer.grid).or_else(|| guazzo_core::transform::grid_bbox(&layer.grid))
        else {
            self.status = "The smart object has no footprint to fill".into();
            return;
        };
        let before = self.doc.clone();
        let name = layer.name.clone();
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".into());
        let Some(layer) = self.doc.find_mut(id) else {
            return;
        };
        render_smart_into_grid(
            &mut layer.grid,
            &source,
            SmartRect {
                x: bbox.x as f64,
                y: bbox.y as f64,
                w: bbox.w as f64,
                h: bbox.h as f64,
            },
        );
        layer.smart = Some(source);
        self.push_document_snapshot(&format!("Replace Contents — {name}"), before);
        self.status = format!("Smart object updated — {file_name}");
    }

    fn rasterize_type(&mut self) {
        let id = self.active;
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        if layer.text_data.is_none() {
            self.status = "This layer has no live type".into();
            return;
        }
        let before = self.doc.clone();
        let name = layer.name.clone();
        if let Some(layer) = self.doc.find_mut(id) {
            layer.text_data = None;
        }
        self.push_document_snapshot(&format!("Rasterize Type {name}"), before);
        self.status = format!("“{name}” rasterized");
    }

    fn merge_down(&mut self) {
        let before = self.doc.clone();
        match self.doc.merge_down(self.active) {
            Ok(below) => {
                self.push_document_snapshot("Merge Down", before);
                self.active = below;
                self.status = "Merged down".into();
            }
            Err(err) => self.status = err,
        }
    }

    /// Replace the stack with one flattened layer holding the composite.
    fn flatten_image(&mut self) {
        if self.doc.layer_count() < 2 {
            self.status = "Flatten needs at least two layers".into();
            return;
        }
        let pixels = match self.doc.composite() {
            Ok(pixels) => pixels,
            Err(err) => {
                self.status = format!("Flatten failed: {err}");
                return;
            }
        };
        let (w, h) = (self.doc.width, self.doc.height);
        let mut next = match Document::new(w, h) {
            Ok(doc) => doc,
            Err(_) => {
                self.status = "Flatten failed: bad canvas size".into();
                return;
            }
        };
        let flat = next.add_layer("Flattened");
        if let Some(layer) = next.find_mut(flat) {
            let _ = layer.grid.write_rect(0, 0, w, h, &pixels);
        }
        self.replace_document_with_history(next, "Flatten Image");
        self.active = flat;
        self.status = "Flattened into one layer".into();
    }

    fn delete_layer(&mut self) {
        let id = self.active;
        if self.doc.layer_count() <= 1 {
            self.status = "Cannot delete the last layer".into();
            return;
        }
        let before = self.doc.clone();
        let label = match self.doc.find(id).map(|l| l.kind) {
            Some(LayerKind::Group) => "Delete Group",
            _ => "Delete Layer",
        };
        if self.doc.find(id).is_some() {
            self.doc.remove_layer(id);
        }
        self.select_top_layer();
        self.push_document_snapshot(label, before);
    }

    fn select_top_layer(&mut self) {
        if let Some(id) = self.doc.all_layers().last().copied() {
            self.active = id;
        }
    }

    fn export_png(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("guazzo.png")
            .save_file()
        else {
            return;
        };
        let result = self
            .doc
            .composite()
            .and_then(|rgba| encode_png(&rgba, self.doc.width as u32, self.doc.height as u32))
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        self.status = match result {
            Ok(()) => format!("Exported {}", path.display()),
            Err(err) => err,
        };
    }

    fn export_jpeg(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("JPEG", &["jpg", "jpeg"])
            .set_file_name("guazzo.jpg")
            .save_file()
        else {
            return;
        };
        let result = self
            .doc
            .composite()
            .and_then(|rgba| encode_jpeg(&rgba, self.doc.width as u32, self.doc.height as u32, 92))
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        self.status = match result {
            Ok(()) => format!("Exported {}", path.display()),
            Err(err) => err,
        };
    }

    fn export_webp(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("WebP", &["webp"])
            .set_file_name("guazzo.webp")
            .save_file()
        else {
            return;
        };
        let result = self
            .doc
            .composite()
            .and_then(|rgba| {
                encode_webp_lossless(&rgba, self.doc.width as u32, self.doc.height as u32)
            })
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        self.status = match result {
            Ok(()) => format!("Exported {}", path.display()),
            Err(err) => err,
        };
    }

    fn open_project(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Guazzo project", &["json", "guazzo"])
            .pick_file()
        else {
            return;
        };
        self.open_project_path(path);
    }

    fn open_project_path(&mut self, path: PathBuf) {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        let load = text.and_then(|text| {
            let value: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| e.to_string())?;
            deserialize_project(&value)
        });
        match load {
            Ok(load) => {
                self.replace_document(load.doc);
                self.file = Some(path.clone());
                self.doc_name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Untitled")
                    .to_string();
                self.status = if load.warnings.is_empty() {
                    format!("Opened {}", path.display())
                } else {
                    format!("Opened with {} repair notes", load.warnings.len())
                };
            }
            Err(err) => self.status = err,
        }
    }

    fn save_project(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Guazzo project", &["json", "guazzo"])
            .set_file_name("project.guazzo.json")
            .save_file()
        else {
            return;
        };
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled");
        let value = serialize_project(&self.doc, name);
        let result = serde_json::to_vec_pretty(&value)
            .map_err(|e| e.to_string())
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        match result {
            Ok(()) => {
                self.file = Some(path.clone());
                self.doc_name = name.to_string();
                self.status = format!("Saved {}", path.display());
            }
            Err(err) => self.status = err,
        }
    }

    fn import_image(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "gif", "bmp", "webp"])
            .pick_file()
        else {
            return;
        };
        self.import_image_path(path);
    }

    fn import_image_path(&mut self, path: PathBuf) {
        let decoded = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| decode_image(&bytes));
        let image = match decoded {
            Ok(image) => image,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        let mut doc = match Document::new(image.width as i64, image.height as i64) {
            Ok(doc) => doc,
            Err(err) => {
                self.status = format!("{err:?}");
                return;
            }
        };
        let id = doc.add_layer("Image");
        if let Some(layer) = doc.find_mut(id) {
            let _ =
                layer
                    .grid
                    .write_rect(0, 0, image.width as i64, image.height as i64, &image.rgba);
        }
        self.replace_document(doc);
        self.active = id;
        self.doc_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled")
            .to_string();
        self.status = format!("Imported {}", path.display());
    }

    fn import_psd(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Photoshop", &["psd", "psb"])
            .pick_file()
        else {
            return;
        };
        self.import_psd_path(path);
    }

    fn import_psd_path(&mut self, path: PathBuf) {
        let imported = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| psd_to_document(&bytes));
        match imported {
            Ok(imported) => {
                let notes = imported.warnings.len();
                self.replace_document(imported.doc);
                self.doc_name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Untitled")
                    .to_string();
                self.status = if notes == 0 {
                    format!("Imported {}", path.display())
                } else {
                    format!("Imported with {notes} avoided features")
                };
            }
            Err(err) => self.status = err,
        }
    }

    fn export_psd(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Photoshop", &["psd"])
            .set_file_name("guazzo.psd")
            .save_file()
        else {
            return;
        };
        let result = document_to_psd_with_notes(&self.doc).and_then(|(bytes, notes)| {
            std::fs::write(&path, bytes)
                .map(|()| notes)
                .map_err(|e| e.to_string())
        });
        self.status = match result {
            Ok(notes) if notes.is_empty() => format!("Exported {}", path.display()),
            Ok(notes) => format!(
                "Exported {} with {} avoided feature(s): {}",
                path.display(),
                notes.len(),
                notes.join("; ")
            ),
            Err(err) => err,
        };
    }

    fn open_path(&mut self, path: PathBuf) {
        match open_kind(&path) {
            Some(OpenKind::Project) => self.open_project_path(path),
            Some(OpenKind::Psd) => self.import_psd_path(path),
            Some(OpenKind::Image) => self.import_image_path(path),
            None => {
                self.status = format!("Unsupported file type: {}", path.display());
            }
        }
    }

    fn new_document(&mut self) {
        let presets = builtin_presets();
        if let Some(first) = presets.first() {
            let [w, h] = dimensions_to_pixels(first.w, first.h, first.unit, first.dpi, 16_384.0);
            self.new_w = w;
            self.new_h = h;
        }
        self.new_preset = 0;
        self.new_white = true;
        self.new_open = true;
    }

    fn create_new_document(&mut self) {
        let Ok(mut doc) = Document::new(self.new_w, self.new_h) else {
            self.status = "New document: dimensions out of range".into();
            return;
        };
        if self.new_white {
            doc.add_background("Background");
        } else {
            doc.add_layer("Layer 1");
        }
        self.replace_document(doc);
        self.history = History::default();
        self.file = None;
        self.doc_name = "Untitled".into();
        self.mask_edit = false;
        self.mask_overlay = false;
        self.drag_layer = None;
        self.drag_hover = None;
        self.layer_prop_before = None;
        self.stroke_before = None;
        self.text.open = false;
        self.text_session = None;
        self.text_press = None;
        self.resize_open = false;
        self.new_open = false;
        // Tool options return to the documented defaults for a new document.
        self.contiguous = true;
        self.clone_aligned = true;
        self.clone_offset = None;
        self.marquee_shape = MarqueeShape::Rect;
        self.pen_freeform = false;
        self.ff_points.clear();
        self.dodge_mode = DodgeBurnMode::Dodge;
        self.burn_mode = DodgeBurnMode::Burn;
        self.sponge_mode = SpongeMode::Desaturate;
        self.blur_mode = FocusModeChoice::Blur;
        self.sharpen_mode = FocusModeChoice::Sharpen;
        self.smudge_mode = FocusModeChoice::Smudge;
        self.brush_tip = BrushTipKind::Round;
        self.brush_smooth = 0.0;
        self.brush_airbrush = false;
        self.brush_pressure = false;
        self.brush_dual_tip = DualTipKind::None;
        self.brush_dual_scale = 100.0;
        self.brush_settings = BrushSettings {
            smoothing: 0.0,
            ..Default::default()
        };
        self.stylus_pressure = 1.0;
        self.brush_smooth_pos = None;
        self.brush_smooth_target = None;
        self.airbrush_pos = None;
        self.airbrush_tick = None;
        self.status = format!("New document {} × {}", self.new_w, self.new_h);
    }

    fn push_selection_history(&mut self, label: &str, before: Option<SelectionMask>) {
        let after = self.doc.selection.clone();
        let same = match (&before, &after) {
            (None, None) => true,
            (Some(a), Some(b)) => a.identical(b),
            _ => false,
        };
        if same {
            return;
        }
        self.history.push(HistoryEntry {
            label: label.into(),
            bytes: 0,
            undo: Box::new(move |doc| doc.selection = before.clone()),
            redo: Box::new(move |doc| doc.selection = after.clone()),
        });
    }

    fn begin_change(&mut self) {
        self.stroke_before = self.doc.find(self.active).and_then(|layer| {
            if self.mask_edit {
                layer.mask.as_ref().map(capture_tiles)
            } else {
                Some(capture_tiles(&layer.grid))
            }
        });
    }

    fn commit_change(&mut self, label: &str) {
        let Some(before) = self.stroke_before.take() else {
            return;
        };
        let id = self.active;
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        let (target, grid) = if self.mask_edit {
            match layer.mask.as_ref() {
                Some(mask) => (SnapshotTarget::Mask(id), mask),
                None => return,
            }
        } else {
            (SnapshotTarget::Layer(id), &layer.grid)
        };
        if let Some(entry) = snapshot_command(target, label, before, grid, None, 0) {
            self.history.push(entry);
        }
    }

    fn undo(&mut self) {
        let ok = self.history.undo(&mut self.doc);
        if ok {
            self.dirty = true;
            self.status = format!("Undo ({})", self.history.position());
        }
    }

    fn redo(&mut self) {
        if self.history.redo(&mut self.doc) {
            self.dirty = true;
            self.status = "Redo".into();
        }
    }

    fn layer_rows(&self) -> Vec<(LayerId, usize)> {
        fn walk(
            doc: &Document,
            parent: Option<LayerId>,
            depth: usize,
            out: &mut Vec<(LayerId, usize)>,
        ) {
            let mut ids = doc.layer_ids_in(parent);
            ids.reverse();
            for id in ids {
                out.push((id, depth));
                if doc.find(id).is_some_and(|l| l.kind == LayerKind::Group) {
                    walk(doc, Some(id), depth + 1, out);
                }
            }
        }
        let mut rows = Vec::new();
        walk(&self.doc, None, 0, &mut rows);
        rows
    }

    fn layer_context_menu(&mut self, ui: &mut egui::Ui, id: LayerId) {
        let is_group = self
            .doc
            .find(id)
            .is_some_and(|l| l.kind == LayerKind::Group);
        if ui.button("Duplicate Layer").clicked() {
            self.active = id;
            self.duplicate_layer();
            ui.close();
        }
        if ui
            .add_enabled(
                self.doc.layer_count() > 1,
                egui::Button::new("Delete Layer"),
            )
            .clicked()
        {
            self.active = id;
            self.delete_layer();
            ui.close();
        }
        ui.separator();
        if ui.button("Raise Layer").clicked() {
            self.active = id;
            self.move_layer(1);
            ui.close();
        }
        if ui.button("Lower Layer").clicked() {
            self.active = id;
            self.move_layer(-1);
            ui.close();
        }
        ui.separator();
        if ui.button("New Group").clicked() {
            self.active = id;
            self.new_group();
            ui.close();
        }
        if ui.button("Group Layers").clicked() {
            self.active = id;
            self.group_selected_layer();
            ui.close();
        }
        if is_group
            && ui
                .add_enabled(self.doc.layer_count() > 1, egui::Button::new("Ungroup"))
                .clicked()
        {
            self.active = id;
            self.ungroup_selected_layer();
            ui.close();
        }
        ui.separator();
        let can_smart = self.doc.find(id).is_some_and(|l| {
            l.kind == LayerKind::Pixel && l.smart.is_none() && l.text_data.is_none()
        });
        if ui
            .add_enabled(can_smart, egui::Button::new("Convert to Smart Object"))
            .clicked()
        {
            self.active = id;
            self.convert_to_smart_object();
            ui.close();
        }
        let is_smart = self.doc.find(id).is_some_and(|l| l.smart.is_some());
        if ui
            .add_enabled(is_smart, egui::Button::new("Rasterize Smart Object"))
            .clicked()
        {
            self.active = id;
            self.rasterize_smart_object();
            ui.close();
        }
        if ui
            .add_enabled(
                is_smart,
                egui::Button::new("Replace Smart Object Contents…"),
            )
            .clicked()
        {
            self.active = id;
            self.replace_smart_contents();
            ui.close();
        }
        let has_type = self.doc.find(id).is_some_and(|l| l.text_data.is_some());
        if ui
            .add_enabled(has_type, egui::Button::new("Rasterize Type"))
            .clicked()
        {
            self.active = id;
            self.rasterize_type();
            ui.close();
        }
        let groups: Vec<(LayerId, String)> = self
            .doc
            .all_layers()
            .into_iter()
            .filter(|gid| {
                *gid != id
                    && !self.group_contains(id, *gid)
                    && self
                        .doc
                        .find(*gid)
                        .is_some_and(|l| l.kind == LayerKind::Group)
            })
            .filter_map(|gid| self.doc.find(gid).map(|g| (gid, g.name.clone())))
            .collect();
        if !groups.is_empty() {
            ui.menu_button("Move Into", |ui| {
                for (gid, name) in groups {
                    if ui.button(name).clicked() {
                        self.active = id;
                        self.move_layer_into_group(gid);
                        ui.close();
                    }
                }
            });
        }
        if matches!(self.doc.parent_of(id), Some(Some(_)))
            && ui.button("Move Out of Group").clicked()
        {
            self.active = id;
            self.move_layer_out_of_group();
            ui.close();
        }
    }

    fn draw_layer_eye(ui: &egui::Ui, rect: egui::Rect, visible: bool) {
        let p = ui.painter();
        let c = rect.center();
        let r = rect.width().min(rect.height()) * 0.5;
        let st = egui::Stroke::new(1.2_f32, ui.visuals().text_color());
        p.add(egui::Shape::line(
            vec![
                egui::pos2(c.x - 0.85 * r, c.y),
                egui::pos2(c.x - 0.35 * r, c.y - 0.55 * r),
                egui::pos2(c.x + 0.35 * r, c.y - 0.55 * r),
                egui::pos2(c.x + 0.85 * r, c.y),
                egui::pos2(c.x + 0.35 * r, c.y + 0.55 * r),
                egui::pos2(c.x - 0.35 * r, c.y + 0.55 * r),
                egui::pos2(c.x - 0.85 * r, c.y),
            ],
            st,
        ));
        if visible {
            p.circle_filled(c, 0.25 * r, ui.visuals().text_color());
        } else {
            p.line_segment(
                [
                    egui::pos2(c.x - 0.7 * r, c.y + 0.7 * r),
                    egui::pos2(c.x + 0.7 * r, c.y - 0.7 * r),
                ],
                egui::Stroke::new(1.5_f32, ui.visuals().text_color()),
            );
        }
    }

    fn draw_layer_lock(ui: &egui::Ui, rect: egui::Rect, locked: bool) {
        let p = ui.painter();
        let c = rect.center();
        let r = rect.width().min(rect.height()) * 0.5;
        let col = if locked {
            ui.visuals().text_color()
        } else {
            egui::Color32::from_gray(100)
        };
        let st = egui::Stroke::new(1.2_f32, col);
        p.rect_stroke(
            egui::Rect::from_center_size(
                egui::pos2(c.x, c.y + 0.15 * r),
                egui::vec2(1.2 * r, 0.9 * r),
            ),
            1.5,
            st,
            egui::StrokeKind::Outside,
        );
        p.line_segment(
            [
                egui::pos2(c.x - 0.45 * r, c.y - 0.15 * r),
                egui::pos2(c.x - 0.45 * r, c.y - 0.55 * r),
            ],
            st,
        );
        p.line_segment(
            [
                egui::pos2(c.x - 0.45 * r, c.y - 0.55 * r),
                egui::pos2(c.x + 0.45 * r, c.y - 0.55 * r),
            ],
            st,
        );
        p.line_segment(
            [
                egui::pos2(c.x + 0.45 * r, c.y - 0.55 * r),
                egui::pos2(c.x + 0.45 * r, c.y - 0.15 * r),
            ],
            st,
        );
    }

    fn draw_layer_thumb(&mut self, ui: &mut egui::Ui, rect: egui::Rect, id: LayerId) {
        ui.painter()
            .rect_filled(rect, 2.0, egui::Color32::from_rgb(38, 42, 48));
        let doc_w = self.doc.width;
        let doc_h = self.doc.height;
        let aspect = if doc_h > 0 {
            doc_w as f32 / doc_h as f32
        } else {
            1.0
        };
        let inner = rect.shrink(2.0);
        let (tw, th) = if inner.width() / inner.height().max(1.0) > aspect {
            let h = inner.height();
            (h * aspect, h)
        } else {
            let w = inner.width();
            (w, w / aspect.max(0.01))
        };
        let target = egui::Rect::from_center_size(inner.center(), egui::vec2(tw, th));

        let thumb = {
            let Some(layer) = self.doc.find(id) else {
                return;
            };
            let w = layer.grid.width() as i64;
            let h = layer.grid.height() as i64;
            if w <= 0 || h <= 0 || layer.grid.allocated() == 0 {
                None
            } else {
                let key = layer_thumb_key(&layer.grid, doc_w, doc_h);
                if let Some((cached_key, texture)) = self.layer_thumb_cache.get(&id) {
                    if *cached_key == key {
                        Some(texture.clone())
                    } else {
                        None
                    }
                } else {
                    None
                }
                .or_else(|| {
                    let mut rgba = vec![0u8; (w * h * 4) as usize];
                    if layer.grid.read_rect(0, 0, w, h, &mut rgba).is_err() {
                        return None;
                    }
                    let max_w = target.width().max(8.0) as usize;
                    let max_h = target.height().max(8.0) as usize;
                    let (thumb, tw, th) =
                        thumbnail_rgba(&rgba, w as usize, h as usize, max_w, max_h)?;
                    let image = egui::ColorImage::from_rgba_unmultiplied([tw, th], &thumb);
                    let texture = ui.ctx().load_texture(
                        format!("layer-thumb-{id}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.layer_thumb_cache.insert(id, (key, texture.clone()));
                    Some(texture)
                })
            }
        };

        if let Some(texture) = thumb {
            ui.painter().image(
                texture.id(),
                target,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else if let Some(layer) = self.doc.find(id) {
            let colour = match layer.kind {
                LayerKind::Group => egui::Color32::from_rgb(52, 64, 82),
                LayerKind::Adjust => egui::Color32::from_rgb(74, 58, 82),
                LayerKind::Fill => egui::Color32::from_rgb(58, 74, 58),
                LayerKind::Pixel => egui::Color32::from_rgb(38, 42, 48),
            };
            ui.painter().rect_filled(target, 1.0, colour);
        }

        ui.painter().rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(90)),
            egui::StrokeKind::Outside,
        );
    }

    fn layers_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Fill the dock width, keeping a 12px right gutter so the dark list
        // inset and the layer-row M badges are never clipped.
        let width = (ui.available_width() - 12.0).max(180.0);
        let body_rect =
            egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, self.layers_height));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(17, 19, 24))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .corner_radius(8.0)
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(70)))
                .show(ui, |ui| {
                    let outer_rect = ui.available_rect_before_wrap();
                    if let Some(active) = self.doc.find(self.active).cloned() {
                        let id = self.active;
                        let mut blend = active.blend_mode.clone();
                        ui.horizontal(|ui| {
                            ui.label("Blend");
                            egui::ComboBox::from_id_salt("panel_blend")
                                .selected_text(blend.clone())
                                .width(ui.available_width().min(240.0))
                                .show_ui(ui, |ui| {
                                    for mode in LAYER_BLEND_MODES {
                                        ui.selectable_value(&mut blend, mode.to_string(), mode);
                                    }
                                });
                        });
                        if blend != active.blend_mode {
                            self.set_layer_blend(id, blend);
                        }
                        let mut opacity = active.opacity;
                        let before = opacity;
                        ui.horizontal(|ui| {
                            ui.label("Opacity");
                            let response = ui
                                .add(egui::Slider::new(&mut opacity, 0.0..=1.0).show_value(false));
                            ui.label(format!("{:.0}%", opacity * 100.0));
                            if response.changed() && (opacity - before).abs() > 1e-6 {
                                if self.layer_prop_before.is_none() {
                                    self.layer_prop_before = Some(self.doc.clone());
                                }
                                self.layer_prop_dirty = true;
                                if let Some(layer) = self.doc.find_mut(id) {
                                    layer.opacity = opacity;
                                }
                                self.dirty = true;
                            }
                            if response.drag_stopped()
                                || (response.changed()
                                    && !response.dragged()
                                    && (opacity - before).abs() > 1e-6)
                            {
                                let label = format!("Layer Opacity {:.0}%", opacity * 100.0);
                                self.commit_layer_property(&label);
                            }
                        });
                    }
                    let rows = self.layer_rows();
                    if self.drag_layer.is_some() {
                        self.drag_hover = None;
                    }
                    // Keep the dock spare height inside the layer-list inset
                    // instead of leaving an empty strip below the buttons.
                    let buttons_height = 24.0;
                    let remaining_height =
                        (outer_rect.max.y - ui.cursor().min.y - buttons_height - 8.0).max(80.0);
                    egui::Frame::new()
                        .fill(egui::Color32::from_rgb(6, 7, 10))
                        .inner_margin(egui::Margin::symmetric(6, 8))
                        .corner_radius(6.0)
                        .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(48)))
                        .show(ui, |ui| {
                            ui.set_min_height(remaining_height);
                            egui::ScrollArea::vertical()
                                .id_salt("layers_scroll")
                                .show(ui, |ui| {
                                    for (id, depth) in rows {
                                        self.layer_row(ui, id, depth);
                                        ui.add_space(10.0);
                                    }
                                });
                        });
                    if self.drag_layer.is_some() && ctx.input(|i| i.pointer.any_released()) {
                        self.finish_layer_drag();
                    }
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("+").on_hover_text("New layer").clicked() {
                            let id = self.doc.add_layer("Layer");
                            self.active = id;
                            self.dirty = true;
                        }
                        if ui.button("Dup").on_hover_text("Duplicate layer").clicked() {
                            self.duplicate_layer();
                        }
                        if ui.button("Up").on_hover_text("Raise layer").clicked() {
                            self.move_layer(1);
                        }
                        if ui.button("Dn").on_hover_text("Lower layer").clicked() {
                            self.move_layer(-1);
                        }
                        if ui.button("Merge").on_hover_text("Merge down").clicked() {
                            self.merge_down();
                        }
                        if ui.button("FX").on_hover_text("Layer style").clicked() {
                            self.open_effects();
                        }
                        if ui.button("Del").on_hover_text("Delete layer").clicked() {
                            self.delete_layer();
                        }
                    });
                });
        });
        let used_height = body_rect.max.y - ui.cursor().min.y;
        if used_height > 0.0 {
            ui.allocate_space(egui::vec2(0.0, used_height));
        }

        let (grip_rect, grip) =
            ui.allocate_exact_size(egui::vec2(body_rect.width(), 10.0), egui::Sense::drag());
        if grip.dragged() {
            self.layers_height = (self.layers_height + grip.drag_delta().y).clamp(120.0, 420.0);
        }
        let grip_bg = if grip.dragged() {
            egui::Color32::from_gray(58)
        } else if grip.hovered() {
            egui::Color32::from_gray(44)
        } else {
            egui::Color32::from_gray(28)
        };
        let grip_line = if grip.hovered() || grip.dragged() {
            egui::Color32::from_rgb(160, 190, 235)
        } else {
            egui::Color32::from_gray(120)
        };
        ui.painter().rect_filled(grip_rect, 3.0, grip_bg);
        let centre = grip_rect.center();
        for offset in [-3.0_f32, 0.0, 3.0] {
            ui.painter().line_segment(
                [
                    egui::pos2(centre.x - 20.0, centre.y + offset),
                    egui::pos2(centre.x + 20.0, centre.y + offset),
                ],
                egui::Stroke::new(1.5_f32, grip_line),
            );
        }
        grip.on_hover_cursor(egui::CursorIcon::ResizeVertical)
            .on_hover_text("Drag to resize the Layers panel");
    }

    fn layer_row(&mut self, ui: &mut egui::Ui, id: LayerId, depth: usize) {
        let (name, kind, visible, has_mask, has_effects) = match self.doc.find(id) {
            Some(layer) => (
                layer.name.clone(),
                layer.kind,
                layer.visible,
                layer.mask.is_some(),
                layer.effects.is_some(),
            ),
            None => return,
        };
        let selected = id == self.active;
        ui.set_min_height(22.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0 * depth as f32);
            let (eye_rect, eye) =
                ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
            Self::draw_layer_eye(ui, eye_rect, visible);
            if eye.clicked() {
                self.set_layer_visible(id, !visible);
            }
            let (lock_rect, lock) =
                ui.allocate_exact_size(egui::vec2(14.0, 16.0), egui::Sense::click());
            let locked = self.doc.find(id).is_some_and(|l| l.locked);
            Self::draw_layer_lock(ui, lock_rect, locked);
            if lock.clicked() {
                self.set_layer_locked(id, !locked);
            }
            let thumb_rect = ui
                .allocate_exact_size(egui::vec2(22.0, 18.0), egui::Sense::hover())
                .0;
            self.draw_layer_thumb(ui, thumb_rect, id);
            let label = match kind {
                LayerKind::Group => format!("{name} (group)"),
                LayerKind::Adjust => format!("{name} (adjust)"),
                LayerKind::Fill => format!("{name} (fill)"),
                LayerKind::Pixel => name.clone(),
            };
            let label = if label.chars().count() > 22 {
                label.chars().take(21).collect::<String>() + "…"
            } else {
                label
            };
            let response = ui.selectable_label(selected, label);
            // A fixed-width right column keeps the M button on the same
            // vertical line for every row; FX/MASK sit to its left.
            let spare = ui.available_size_before_wrap();
            let right_width = 90.0_f32.min(spare.x.max(0.0));
            ui.allocate_space(egui::vec2((spare.x - right_width).max(0.0), 0.0));
            ui.allocate_ui_with_layout(
                egui::vec2(right_width, 22.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui
                        .add_sized([24.0, 22.0], egui::Button::new("M"))
                        .on_hover_text(if has_mask {
                            "Delete layer mask"
                        } else {
                            "Add layer mask"
                        })
                        .clicked()
                    {
                        self.active = id;
                        if has_mask {
                            self.delete_layer_mask();
                        } else {
                            self.add_layer_mask(false);
                        }
                    }
                    if has_mask {
                        ui.label("MASK").on_hover_text("Layer mask");
                    }
                    if has_effects {
                        ui.label("FX").on_hover_text("Layer style applied");
                    }
                },
            );
            let drag = ui.interact(
                response.rect,
                ui.id().with(("layer-drag", id)),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() || drag.clicked() {
                self.active = id;
            }
            if drag.drag_started() {
                self.drag_layer = Some(id);
                self.drag_hover = None;
            }
            if self.drag_layer.is_some() && drag.hovered() {
                self.drag_hover = Some(id);
                ui.painter().rect_stroke(
                    response.rect.expand(1.0),
                    3.0,
                    egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(80, 150, 255)),
                    egui::StrokeKind::Outside,
                );
            }
            if drag.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            response.context_menu(|ui| self.layer_context_menu(ui, id));
        });
    }
}

impl GuazzoApp {
    #[allow(dead_code)]
    fn open_text(&mut self, x: f32, y: f32) {
        self.commit_text_session();
        self.text.open = true;
        self.text.x = x as f64;
        self.text.y = y as f64;
        self.text.content.clear();
        self.text.wrap = None;
        self.text.editing = None;
        self.text.original_lines = None;
        self.text.original_content.clear();
        self.status = "Text tool — type, then Apply".into();
    }

    fn text_layer_at(&self, x: f32, y: f32) -> Option<LayerId> {
        for id in self.doc.all_layers().into_iter().rev() {
            let Some(layer) = self.doc.find(id) else {
                continue;
            };
            // Hidden text cannot be clicked through to: the pixels are not
            // on the canvas, so opening its editor from a click would be a
            // surprise.
            if !layer.visible || layer.opacity <= 0.0 {
                continue;
            }
            let Some(meta) = &layer.text_data else {
                continue;
            };
            let mx = meta.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let my = meta.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let mw = meta.get("w").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let mh = meta.get("h").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let ang = meta.get("angle").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let rad = ang.to_radians();
            let dx = x - (mx + mw * 0.5);
            let dy = y - (my + mh * 0.5);
            let lx = dx * rad.cos() + dy * rad.sin() + mw * 0.5;
            let ly = -dx * rad.sin() + dy * rad.cos() + mh * 0.5;
            if lx >= 0.0 && ly >= 0.0 && lx <= mw.max(16.0) && ly <= mh.max(16.0) {
                return Some(id);
            }
        }
        None
    }

    fn rotate_rgba(src: &RasterText, angle: f32) -> RasterText {
        let rad = angle.to_radians();
        let (c, s) = (rad.cos(), rad.sin());
        let (w, h) = (src.width as f32, src.height as f32);
        let nw = (w * c.abs() + h * s.abs()).ceil() as usize;
        let nh = (w * s.abs() + h * c.abs()).ceil() as usize;
        let mut rgba = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                let dx = x as f32 + 0.5 - nw as f32 * 0.5;
                let dy = y as f32 + 0.5 - nh as f32 * 0.5;
                let sx = (dx * c + dy * s + w * 0.5 - 0.5) as i64;
                let sy = (-dx * s + dy * c + h * 0.5 - 0.5) as i64;
                if sx < 0 || sy < 0 || sx >= w as i64 || sy >= h as i64 {
                    continue;
                }
                let si = (sy as usize * src.width + sx as usize) * 4;
                let di = (y * nw + x) * 4;
                rgba[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
            }
        }
        RasterText {
            rgba,
            width: nw,
            height: nh,
        }
    }
    /// Body of the floating Note window. Split out so the caret-field
    /// registration at this real call site can be exercised by tests.
    /// Returns true when Close was clicked.
    fn note_editor_ui(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        ui.label("Note (session only)");
        let note_field = ui.text_edit_multiline(&mut self.note_draft);
        self.register_text_field(note_field.id);
        if note_field.changed() {
            if let Some(note) = self.notes.get_mut(index) {
                note.text = self.note_draft.clone();
            }
        }
        ui.button("Close").clicked()
    }

    /// Record a caret field drawn this frame. Only real text editors are
    /// registered, never numeric DragValues: focus on those is sticky and
    /// must not swallow global shortcuts.
    fn register_text_field(&mut self, id: egui::Id) {
        self.text_fields_now.insert(id);
    }

    /// Roll the caret-field registry over at the top of a frame. Focus always
    /// refers to the previous frame's widgets, so the previous frame's ids are
    /// what the shortcut gate must compare against.
    fn rotate_text_fields(&mut self) {
        self.text_fields_last = std::mem::take(&mut self.text_fields_now);
    }

    /// Does a text editor own the keyboard this frame? Every global shortcut
    /// that would otherwise fire while typing checks this first.
    ///
    /// This deliberately does not ask egui whether any widget has focus:
    /// focus is sticky (a DragValue keeps it after a click), so that test
    /// would disable every shortcut until the focused widget disappears.
    /// Instead it matches the focused widget against the caret fields that
    /// were registered last frame, plus open editors and popups (the colour
    /// picker and menus own the keyboard too).
    fn text_editing(&self, ctx: &egui::Context) -> bool {
        self.text_session.is_some()
            || self.text.open
            || self.runs.open
            || egui::Popup::is_any_open(ctx)
            || ctx
                .memory(|m| m.focused())
                .is_some_and(|id| self.text_fields_last.contains(&id))
    }

    /// Every global shortcut that must not fire while a text editor owns the
    /// keyboard. Split out of the update loop so the gate can be exercised
    /// directly by tests.
    fn handle_global_shortcuts(&mut self, ctx: &egui::Context, typing: bool) {
        if self.overview_open {
            return;
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::T) && i.modifiers.command) {
            self.add_tab();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::J) && i.modifiers.command) {
            self.duplicate_layer();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::E) && i.modifiers.command) {
            self.merge_down();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::W) && i.modifiers.command) {
            let index = self.tab_index;
            self.close_tab(index);
        }
        if self.tool != Tool::PolyLasso {
            self.poly_points.clear();
            self.poly_cursor = None;
        }
        if self.tool != Tool::Magnetic {
            self.magnetic_points.clear();
        }
        if self.tool != Tool::Transform
            && (self.transform_box.is_some() || self.transform_preview_tex.is_some())
        {
            self.clear_transform_state();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Z) && i.modifiers.command) {
            self.undo();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Y) && i.modifiers.command) {
            self.redo();
        }
        if !typing && self.tool == Tool::Pen {
            if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.commit_pen_path();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Backspace)) {
                self.pen_anchors.pop();
                self.status = "Pen anchor removed".into();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.pen_anchors.clear();
                self.pen_drag = None;
                self.status = "Pen path cancelled".into();
            }
        }
        if !typing && self.tool == Tool::PolyLasso {
            if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                let points = self.poly_points.clone();
                self.commit_polygon_selection(&points);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Backspace)) {
                self.poly_points.pop();
                self.status = "Polygon point removed".into();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.poly_points.clear();
                self.poly_cursor = None;
                self.status = "Polygonal selection cancelled".into();
            }
        }
        if !typing && self.tool == Tool::Transform {
            if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.commit_transform();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.cancel_transform();
            }
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
            self.delete_selection();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::A) && i.modifiers.command) {
            self.select_all();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::D) && i.modifiers.command) {
            self.deselect();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Q) && !i.modifiers.command) {
            self.toggle_quick_mask();
        }
        if !typing {
            if ctx.input(|i| i.key_pressed(egui::Key::C) && i.modifiers.command) {
                let merged = ctx.input(|i| i.modifiers.shift);
                self.copy_pixels(merged);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::X) && i.modifiers.command) {
                self.cut_pixels();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::V) && i.modifiers.command) {
                self.paste_pixels();
            }
        }
    }

    fn text_base_style(&self) -> TextBaseStyle {
        TextBaseStyle {
            size: self.text.size,
            color: self.text.color,
            bold: self.text.bold,
            italic: self.text.italic,
            underline: self.text.underline,
            strike: self.text.strike,
            align: self.text.align,
            font: self.text.font.clone(),
        }
    }

    /// Copy the toolbar draft into the live session, so B/I/U/S, size, colour,
    /// font and alignment apply to the text being typed instead of being
    /// discarded on commit.
    fn sync_text_session_style(&mut self) {
        let style = self.text_base_style();
        let Some(session) = self.text_session.as_mut() else {
            return;
        };
        session.size = style.size;
        session.color = style.color;
        session.bold = style.bold;
        session.italic = style.italic;
        session.underline = style.underline;
        session.strike = style.strike;
        session.align = style.align;
        session.font = style.font;
    }

    /// The floating dialog and the runs editor are alternative editors; they
    /// may never be open at the same time as a canvas session.
    fn close_other_text_editors(&mut self) {
        self.text.open = false;
        self.runs.open = false;
        self.text.editing = None;
        self.text.original_lines = None;
        self.text.original_content.clear();
    }

    /// Start point text at a document coordinate. A click with the Text tool
    /// creates auto-width text that grows with its content and stores no wrap.
    fn begin_text_point(&mut self, x: f32, y: f32) {
        let size = self.text.size.clamp(4.0, 400.0);
        let style = TextBaseStyle {
            size,
            color: self.text.color,
            bold: self.text.bold,
            italic: self.text.italic,
            underline: self.text.underline,
            strike: self.text.strike,
            align: self.text.align,
            font: self.text.font.clone(),
        };
        self.close_other_text_editors();
        self.text_session = Some(TextSession {
            layer: None,
            x,
            y,
            w: (size * 6.0).max(48.0),
            h: size * 1.4,
            angle: 0.0,
            text: String::new(),
            size,
            color: style.color,
            align: style.align,
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strike: style.strike,
            font: style.font.clone(),
            wrap: None,
            original_lines: None,
            original_text: String::new(),
            original_style: style,
            original_geometry: TextGeometry {
                x,
                y,
                w: size * 6.0,
                angle: 0.0,
            },
            drag: None,
            focus_requested: false,
            had_focus: false,
            overlay_rect: None,
        });
        self.text_press = None;
        self.dirty = true;
        self.status = "Point text - type, Enter applies, Shift+Enter adds a line".into();
    }

    /// Start paragraph text inside a dragged box: the box width is the wrap
    /// width and the box height follows the wrapped content.
    fn begin_text_paragraph(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.begin_text_point(x, y);
        if let Some(session) = self.text_session.as_mut() {
            session.wrap = Some(w.max(8.0));
            session.w = w.max(8.0);
            session.h = h.max(8.0);
        }
        self.status = "Paragraph text - drag a side to reflow, Enter applies".into();
    }

    /// Reopen a committed text layer. The editable string is rebuilt from every
    /// line and every run, so a multi-run layer never loses runs 2..n.
    fn open_text_session(&mut self, id: LayerId) {
        let Some(meta) = self.doc.find(id).and_then(|layer| layer.text_data.clone()) else {
            return;
        };
        let lines = meta
            .get("lines")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let text = Self::recipe_text(&lines);
        let size = meta.get("size").and_then(|v| v.as_f64()).unwrap_or(48.0) as f32;
        let color = [
            meta.get("color")
                .and_then(|c| c.as_array())
                .and_then(|c| c.first())
                .and_then(|v| v.as_u64())
                .unwrap_or(20) as u8,
            meta.get("color")
                .and_then(|c| c.as_array())
                .and_then(|c| c.get(1))
                .and_then(|v| v.as_u64())
                .unwrap_or(20) as u8,
            meta.get("color")
                .and_then(|c| c.as_array())
                .and_then(|c| c.get(2))
                .and_then(|v| v.as_u64())
                .unwrap_or(20) as u8,
        ];
        let first = lines
            .first()
            .and_then(|line| line.as_array())
            .and_then(|segs| segs.first());
        let flag = |name: &str| {
            first
                .and_then(|seg| seg.get(name))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        };
        let bold = flag("bold");
        let italic = flag("italic");
        let underline = flag("underline");
        let strike = flag("strike");
        let font = first
            .and_then(|seg| seg.get("font"))
            .and_then(|v| v.as_str())
            .filter(|f| !f.trim().is_empty())
            .unwrap_or("Arial")
            .to_string();
        let align = match meta.get("align").and_then(|v| v.as_str()) {
            Some("center") => TextAlign::Center,
            Some("right") => TextAlign::Right,
            _ => TextAlign::Left,
        };
        let x = meta.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let y = meta.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let w = meta.get("w").and_then(|v| v.as_f64()).unwrap_or(240.0) as f32;
        let h = meta
            .get("h")
            .and_then(|v| v.as_f64())
            .unwrap_or(size as f64) as f32;
        let angle = meta.get("angle").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let wrap = meta
            .get("wrap")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite() && *v >= 1.0)
            .map(|v| v as f32);
        let style = TextBaseStyle {
            size,
            color,
            bold,
            italic,
            underline,
            strike,
            align,
            font: font.clone(),
        };
        self.close_other_text_editors();
        self.text.size = size;
        self.text.color = color;
        self.text.bold = bold;
        self.text.italic = italic;
        self.text.underline = underline;
        self.text.strike = strike;
        self.text.align = align;
        self.text.font = font.clone();
        self.text.wrap = wrap;
        self.text_session = Some(TextSession {
            layer: Some(id),
            x,
            y,
            w: w.max(16.0),
            h: h.max(16.0),
            angle,
            text: text.clone(),
            size,
            color,
            align,
            bold,
            italic,
            underline,
            strike,
            font,
            wrap,
            original_lines: if lines.is_empty() {
                None
            } else {
                Some(serde_json::Value::Array(lines))
            },
            original_text: text,
            original_style: style,
            // Raw recipe width, not the minimum session box: the no-op check
            // compares it with the committed box width.
            original_geometry: TextGeometry { x, y, w, angle },
            drag: None,
            focus_requested: false,
            had_focus: false,
            overlay_rect: None,
        });
        self.text_press = None;
        self.active = id;
        self.dirty = true;
        self.status = "Editing text - Enter applies, Esc cancels".into();
    }

    fn cancel_text_session(&mut self) {
        if let Some(session) = self.text_session.take() {
            if let Some(id) = session.layer {
                self.active = id;
            }
            self.dirty = true;
            self.status = "Text edit cancelled".into();
        }
        self.text_press = None;
    }

    /// Editable string for a recipe: every run of every line is concatenated
    /// and lines are separated by a newline.
    fn recipe_text(lines: &[serde_json::Value]) -> String {
        let mut text = String::new();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                text.push('\n');
            }
            if let Some(segs) = line.as_array() {
                for seg in segs {
                    text.push_str(seg.get("text").and_then(|v| v.as_str()).unwrap_or(""));
                }
            }
        }
        text
    }

    fn run_styles_from_recipe(
        lines: &[serde_json::Value],
        base_size: f32,
        base_color: [u8; 3],
    ) -> Vec<Vec<RunStyle>> {
        lines
            .iter()
            .map(|line| {
                line.as_array()
                    .map(|segs| {
                        segs.iter()
                            .map(|seg| {
                                let color = seg
                                    .get("color")
                                    .and_then(|v| v.as_array())
                                    .filter(|values| values.len() >= 3)
                                    .map(|values| {
                                        [
                                            values[0].as_u64().unwrap_or(20) as u8,
                                            values[1].as_u64().unwrap_or(20) as u8,
                                            values[2].as_u64().unwrap_or(20) as u8,
                                        ]
                                    })
                                    .unwrap_or(base_color);
                                RunStyle {
                                    text: seg
                                        .get("text")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    size: seg
                                        .get("size")
                                        .and_then(|v| v.as_f64())
                                        .map(|v| v as f32)
                                        .unwrap_or(base_size)
                                        .clamp(1.0, 1000.0),
                                    color,
                                    bold: seg
                                        .get("bold")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false),
                                    italic: seg
                                        .get("italic")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false),
                                    underline: seg
                                        .get("underline")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false),
                                    strike: seg
                                        .get("strike")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false),
                                    font: seg
                                        .get("font")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("Arial")
                                        .to_string(),
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect()
    }

    fn recipe_from_run_styles(lines: &[Vec<RunStyle>]) -> Vec<serde_json::Value> {
        lines
            .iter()
            .map(|line| {
                serde_json::Value::Array(
                    line.iter()
                        .map(|run| {
                            serde_json::json!({
                                "text": run.text,
                                "bold": run.bold,
                                "italic": run.italic,
                                "underline": run.underline,
                                "strike": run.strike,
                                "font": run.font,
                                "size": run.size as f64,
                                "color": [run.color[0], run.color[1], run.color[2]],
                            })
                        })
                        .collect(),
                )
            })
            .collect()
    }

    /// One anchor convention for every text commit: the recipe x/y is the
    /// top-left of the unrotated raster. Rotated rasters are expanded by
    /// rotation, so they are centred on the box instead.
    fn text_stamp_origin(
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        angle: f32,
        raster_w: f32,
        raster_h: f32,
    ) -> (i64, i64) {
        if angle.abs() <= 0.01 {
            (x.round() as i64, y.round() as i64)
        } else {
            (
                (x + (w - raster_w) * 0.5).round() as i64,
                (y + (h - raster_h) * 0.5).round() as i64,
            )
        }
    }

    /// Bytes one whole-document snapshot holds. Text undo keeps two document
    /// clones, so an entry budgets the tile footprints it really keeps and the
    /// History byte cap stays honest.
    fn document_snapshot_bytes(doc: &Document) -> u64 {
        let tile = guazzo_core::tile::TILE_BYTES as u64;
        let mut bytes = 0u64;
        for id in doc.all_layers() {
            let Some(layer) = doc.find(id) else {
                continue;
            };
            bytes += layer.grid.allocated() as u64 * tile;
            if let Some(mask) = &layer.mask {
                bytes += mask.allocated() as u64 * tile;
            }
        }
        if let Some(selection) = &doc.selection {
            bytes += selection.allocated_bytes() as u64;
        }
        bytes
    }

    /// Normalise line endings. Pasted Windows text arrives as CRLF; the editor
    /// and the recipe both use a single LF, so every split of user text goes
    /// through here and an explicit line is never lost or merged.
    fn normalize_newlines(text: &str) -> String {
        if text.contains('\r') {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.to_string()
        }
    }

    /// One styled run per line for the plain session text. Shared by the commit
    /// and the rotated live preview so both rasterize exactly the same input.
    fn session_styled_lines(session: &TextSession, size: f32) -> Vec<Vec<RunStyle>> {
        Self::normalize_newlines(&session.text)
            .split('\n')
            .map(|line| {
                vec![RunStyle {
                    text: line.to_string(),
                    size,
                    color: session.color,
                    bold: session.bold,
                    italic: session.italic,
                    underline: session.underline,
                    strike: session.strike,
                    font: session.font.clone(),
                }]
            })
            .collect()
    }

    /// A session with a non-zero angle draws a rotated preview instead of the
    /// visible TextEdit text; angle zero keeps the plain visible overlay.
    fn text_overlay_is_rotated(session: &TextSession) -> bool {
        let angle = session.angle.rem_euclid(360.0);
        angle > 0.01 && angle < 359.99
    }

    /// Draw a text raster on a mesh rotated about the box centre, matching
    /// how commit rotates the pixels before stamping them.
    fn draw_rotated_text(
        painter: &egui::Painter,
        tex: &egui::TextureHandle,
        size: (f32, f32),
        center: egui::Pos2,
        scale: f32,
        angle: f32,
    ) {
        let (w, h) = (size.0 * scale * 0.5, size.1 * scale * 0.5);
        let rot = angle.to_radians();
        let (cr, sr) = (rot.cos(), rot.sin());
        let corner = |dx: f32, dy: f32| {
            egui::pos2(center.x + dx * cr - dy * sr, center.y + dx * sr + dy * cr)
        };
        let mut mesh = egui::Mesh::with_texture(tex.id());
        for (dx, dy, u, v) in [
            (-w, -h, 0.0, 0.0),
            (w, -h, 1.0, 0.0),
            (w, h, 1.0, 1.0),
            (-w, h, 0.0, 1.0),
        ] {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: corner(dx, dy),
                uv: egui::pos2(u, v),
                color: egui::Color32::WHITE,
            });
        }
        mesh.indices.extend([0, 1, 2, 2, 3, 0]);
        painter.add(egui::Shape::mesh(mesh));
    }

    fn rotation_preview_key(session: &TextSession) -> RotationPreviewKey {
        (
            Self::normalize_newlines(&session.text),
            session.size,
            session.color,
            session.align,
            session.font.clone(),
            session.wrap,
            session.bold,
            session.italic,
            session.underline,
            session.strike,
            session.angle.rem_euclid(360.0),
        )
    }

    /// Register the session font with egui once and return the family the
    /// overlay should lay text out with, so the live text and the committed
    /// raster use the same face. Falls back to egui's proportional face when
    /// the platform has no bytes for that family.
    ///
    /// Context::add_font only binds the family for the NEXT frame: laying text
    /// out with FontFamily::Name in the frame that registered it panics in
    /// epaint ("is not bound to any fonts"). The registration frame therefore
    /// returns Proportional and later frames return the bound Name.
    fn overlay_font_family(&mut self, ctx: &egui::Context, family: &str) -> egui::FontFamily {
        let name = family.trim();
        if name.is_empty() {
            return egui::FontFamily::Proportional;
        }
        if self.registered_text_fonts.contains(name) {
            return egui::FontFamily::Name(name.into());
        }
        let Some((bytes, index)) = text_tool::font_data(name) else {
            return egui::FontFamily::Proportional;
        };
        // The face index selects the right face inside a TTC/collection blob.
        let mut data = egui::FontData::from_owned(bytes);
        data.index = index;
        ctx.add_font(egui::epaint::text::FontInsert::new(
            name,
            data,
            vec![egui::epaint::text::InsertFontFamily {
                family: egui::FontFamily::Name(name.into()),
                priority: egui::epaint::text::FontPriority::Highest,
            }],
        ));
        self.registered_text_fonts.insert(name.to_string());
        // add_font binds the family for the next frame only.
        egui::FontFamily::Proportional
    }

    /// The canvas overlay's widget id, shared by the editor and the focus
    /// bookkeeping that decides whether it may take the keyboard back.
    fn text_overlay_id() -> egui::Id {
        egui::Id::new("canvas_text_session_edit")
    }

    /// Keyboard ownership for the overlay's key handling. egui clears a text
    /// edit's focus on Escape before the frame runs, so the focus remembered
    /// from the previous frame is what keeps Escape (and Enter after it) alive.
    fn text_overlay_focused(session: &TextSession, response: &egui::Response) -> bool {
        response.has_focus() || session.had_focus
    }

    /// May the overlay take the keyboard back? Only when nothing else owns it
    /// and the previous owner was the overlay itself (or nobody). egui clears
    /// focus on Escape, so an Escape pressed in another field must never be
    /// mistaken for permission to reclaim focus - and then cancel the session.
    fn text_overlay_should_reclaim(
        ctx: &egui::Context,
        previous_focus: Option<egui::Id>,
        overlay_id: egui::Id,
    ) -> bool {
        ctx.memory(|m| m.focused()).is_none()
            && !egui::Popup::is_any_open(ctx)
            && previous_focus.is_none_or(|id| id == overlay_id)
    }

    /// Enter commits only while the canvas editor owns the keyboard, so Enter
    /// in a note, font or hex field (or any open menu) never commits text.
    /// Shift+Enter and any Ctrl/Alt combination belong to the editor.
    fn text_commit_requested(ctx: &egui::Context, editor_focused: bool) -> bool {
        editor_focused
            && !egui::Popup::is_any_open(ctx)
            && ctx.input(|i| {
                i.key_pressed(egui::Key::Enter)
                    && !i.modifiers.shift
                    && !i.modifiers.command
                    && !i.modifiers.alt
            })
    }

    /// Escape cancels only when the canvas editor owns the keyboard and no
    /// popup is open, so a toolbar menu keeps its own Escape.
    fn text_cancel_requested(ctx: &egui::Context, editor_focused: bool) -> bool {
        editor_focused
            && !egui::Popup::is_any_open(ctx)
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
    }

    /// Click versus drag in screen space, on the longer axis. A gesture that
    /// barely moves is a click (point text), wherever it started.
    fn text_drag_is_box(start: (f32, f32), end: (f32, f32), scale: f32) -> bool {
        let w = (end.0 - start.0).abs();
        let h = (end.1 - start.1).abs();
        w.max(h) * scale >= 6.0
    }

    /// Resolve a finished Text-tool press: a click starts point text, a drag
    /// starts a paragraph box. A press with no reported end point is a click.
    fn finish_text_press(&mut self, start: (f32, f32), end: Option<(f32, f32)>, scale: f32) {
        let (px, py) = start;
        let (rx, ry) = end.unwrap_or(start);
        if Self::text_drag_is_box((px, py), (rx, ry), scale) {
            let w = (rx - px).abs();
            let h = (ry - py).abs();
            self.begin_text_paragraph(px.min(rx), py.min(ry), w, h);
        } else {
            self.begin_text_point(px, py);
        }
    }

    /// A pointer release commits the session only when it did not end a handle
    /// drag and landed outside the editable overlay.
    fn text_release_should_commit(handle_drag: Option<TextDragKind>, outside: bool) -> bool {
        handle_drag.is_none() && outside
    }

    /// Commit the live session: recipe plus raster in one path.
    fn commit_text_session(&mut self) {
        let Some(session) = self.text_session.take() else {
            self.text_press = None;
            return;
        };
        self.text_press = None;
        if session.text.trim().is_empty() {
            // Empty text never takes a layer and never wipes an existing one.
            self.dirty = true;
            self.status = if session.layer.is_some() {
                "Empty text left the layer unchanged".into()
            } else {
                "Text cancelled - nothing to commit".into()
            };
            return;
        }
        if let Some(id) = session.layer {
            if self.doc.find(id).is_none() {
                self.dirty = true;
                self.status = "Text layer is gone".into();
                // Keep the session so the typed text is not silently lost.
                self.text_session = Some(session);
                return;
            }
        }
        let size = session.size.clamp(1.0, 1000.0);
        let wrap = session.wrap.filter(|w| w.is_finite() && *w >= 1.0);
        let current_style = TextBaseStyle {
            size,
            color: session.color,
            bold: session.bold,
            italic: session.italic,
            underline: session.underline,
            strike: session.strike,
            align: session.align,
            font: session.font.clone(),
        };
        let unchanged = session.original_lines.is_some()
            && session.text == session.original_text
            && session.original_style == current_style;
        let (styled, recipe_lines) = if unchanged {
            let lines = session
                .original_lines
                .clone()
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default();
            let styled = Self::run_styles_from_recipe(&lines, size, session.color);
            let recipe = lines.clone();
            (styled, recipe)
        } else {
            // The overlay is one plain string with one base style, so a changed
            // string flattens every run to that base style. Lines are never
            // truncated (CRLF is normalised first) and the box geometry and
            // angle are preserved.
            let styled = Self::session_styled_lines(&session, size);
            let recipe = Self::recipe_from_run_styles(&styled);
            (styled, recipe)
        };
        let Some(mut raster) = rasterize_runs(&styled, session.align, wrap) else {
            self.status = "Text could not be rasterized".into();
            // Keep the session so the typed text is not silently lost.
            self.text_session = Some(session);
            return;
        };
        let unrotated_w = raster.width as f32;
        let unrotated_h = raster.height as f32;
        let angle = session.angle.rem_euclid(360.0);
        let box_w = wrap.unwrap_or(unrotated_w.max(8.0));
        // A commit that changes neither the text, the style nor the box is a
        // no-op: do not clear and re-stamp the pixels, and push no undo entry.
        // Moving, resizing or rotating still commits for real.
        let geometry_unchanged = session.layer.is_some()
            && (session.x - session.original_geometry.x).abs() < 0.5
            && (session.y - session.original_geometry.y).abs() < 0.5
            && (box_w - session.original_geometry.w).abs() < 0.5
            && (angle - session.original_geometry.angle.rem_euclid(360.0)).abs() < 0.01;
        if unchanged && geometry_unchanged {
            self.dirty = true;
            self.status = "Text layer unchanged".into();
            return;
        }
        if angle.abs() > 0.01 {
            raster = Self::rotate_rgba(&raster, angle);
        }
        let normalized_name = Self::normalize_newlines(&session.text);
        let first = normalized_name.lines().next().unwrap_or("Text").trim();
        let name = if first.is_empty() {
            "Text".to_string()
        } else {
            first.chars().take(32).collect::<String>()
        };
        let editing = session.layer.filter(|id| self.doc.find(*id).is_some());
        let before = editing.map(|_| self.doc.clone());
        let id = match editing {
            Some(id) => {
                if let Some(layer) = self.doc.find_mut(id) {
                    layer.grid.clear_allocated();
                }
                id
            }
            None => self.doc.add_layer(&name),
        };
        let (stamp_x, stamp_y) = Self::text_stamp_origin(
            session.x,
            session.y,
            box_w,
            unrotated_h,
            angle,
            raster.width as f32,
            raster.height as f32,
        );
        if !self.stamp_rgba(
            id,
            stamp_x,
            stamp_y,
            &raster.rgba,
            raster.width as i64,
            raster.height as i64,
        ) {
            // Nothing was written (for example the box sits off the canvas).
            // Put the layer back and keep the session so the text is not lost.
            self.rollback_text_stamp(id, before.as_ref());
            self.status = "Text is outside the canvas - nothing written".into();
            self.text_session = Some(session);
            return;
        }
        let align_name = match session.align {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
        };
        let mut meta = serde_json::json!({
            "lines": recipe_lines,
            "x": session.x as f64,
            "y": session.y as f64,
            "w": box_w as f64,
            "h": unrotated_h as f64,
            "size": size as f64,
            "color": [session.color[0], session.color[1], session.color[2]],
            "align": align_name,
            "angle": angle as f64,
        });
        if let Some(w) = wrap {
            meta["wrap"] = serde_json::json!(w as f64);
        }
        if let Some(layer) = self.doc.find_mut(id) {
            layer.text_data = Some(meta);
        }
        if let Some(before) = before {
            // This entry holds two whole-document clones, so budget the tile
            // footprints it really keeps, not zero.
            let before_bytes = Self::document_snapshot_bytes(&before);
            let after = self.doc.clone();
            let bytes = before_bytes + Self::document_snapshot_bytes(&after);
            self.history.push(HistoryEntry {
                label: "Edit Text".into(),
                bytes,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        } else {
            let spot = LayerSpot {
                parent: None,
                index: self.doc.layers.len().saturating_sub(1),
            };
            if let Some(layer) = self.doc.find(id).cloned() {
                self.history.push(layer_add_command(&layer, spot));
            }
        }
        self.active = id;
        self.dirty = true;
        self.status = if editing.is_some() {
            "Text layer updated".into()
        } else {
            "Text layer created".into()
        };
    }

    /// Hit-test the handles in the box's own (unrotated) space, so a rotated
    /// box reacts exactly where its rotated handles are drawn.
    fn text_session_hit(session: &TextSession, x: f32, y: f32, scale: f32) -> Option<TextDragKind> {
        let (hw, hh) = (session.w * 0.5, session.h * 0.5);
        let rad = (-session.angle).to_radians();
        let dx = x - (session.x + hw);
        let dy = y - (session.y + hh);
        let lx = dx * rad.cos() - dy * rad.sin();
        let ly = dx * rad.sin() + dy * rad.cos();
        let scale = scale.max(0.01);
        // The grab radius never exceeds 45% of the smaller half-extent, so
        // neighbouring handles cannot overlap on a small box.
        let grab = (8.0 / scale).clamp(1.0, 40.0).min(hw.min(hh) * 0.45);
        let grab = grab.max(0.5);
        let near = |px: f32, py: f32| px.abs() <= grab && py.abs() <= grab;
        if near(lx + hw, ly + hh) {
            return Some(TextDragKind::TopLeft);
        }
        if near(lx - hw, ly + hh) {
            return Some(TextDragKind::TopRight);
        }
        if near(lx - hw, ly - hh) {
            return Some(TextDragKind::BottomRight);
        }
        if near(lx + hw, ly - hh) {
            return Some(TextDragKind::BottomLeft);
        }
        let grip = 18.0 / scale;
        if lx.abs() <= grab && (ly + hh + grip).abs() <= grab {
            return Some(TextDragKind::Rotate);
        }
        if lx.abs() <= hw && ly.abs() <= hh {
            return Some(TextDragKind::Move);
        }
        None
    }

    /// One frame of drag bookkeeping for the live session, run by the overlay
    /// before the pointer release handler so that handler can still see which
    /// handle the gesture grabbed. A release frame keeps the drag (the handler
    /// consumes it); a mouse-up that never reached the canvas clears it on the
    /// following frame so a lost release cannot leave it stuck.
    fn step_text_drag(
        session: &mut TextSession,
        delta: egui::Vec2,
        scale: f32,
        pointer: Option<(f32, f32)>,
        primary_down: bool,
        any_released: bool,
    ) {
        if !primary_down {
            if !any_released {
                session.drag = None;
            }
        } else if session.drag.is_some() {
            Self::drag_text_session(session, delta, scale, pointer);
        }
    }

    /// Apply one frame of handle movement to the live session.
    fn drag_text_session(
        session: &mut TextSession,
        delta: egui::Vec2,
        scale: f32,
        pointer: Option<(f32, f32)>,
    ) {
        let Some(kind) = session.drag else {
            return;
        };
        let d = delta / scale.max(0.01);
        let rad = session.angle.to_radians();
        let ldx = d.x * rad.cos() + d.y * rad.sin();
        match kind {
            TextDragKind::Move => {
                session.x += d.x;
                session.y += d.y;
            }
            TextDragKind::TopLeft | TextDragKind::BottomLeft => {
                let nw = (session.w - ldx).max(8.0);
                let shift = session.w - nw;
                session.x += shift * rad.cos();
                session.y += shift * rad.sin();
                session.w = nw;
                session.wrap = Some(nw);
            }
            TextDragKind::TopRight | TextDragKind::BottomRight => {
                let nw = (session.w + ldx).max(8.0);
                session.w = nw;
                session.wrap = Some(nw);
            }
            TextDragKind::Rotate => {
                if let Some((px, py)) = pointer {
                    let cx = session.x + session.w * 0.5;
                    let cy = session.y + session.h * 0.5;
                    session.angle =
                        ((py - cy).atan2(px - cx).to_degrees() + 90.0).rem_euclid(360.0);
                }
            }
        }
    }
    fn edit_text_layer(&mut self) {
        // The dialog is an alternative editor: close the canvas session first
        // so only one text model is ever live.
        self.commit_text_session();
        let id = self.active;
        let Some(layer) = self.doc.find(id) else {
            return;
        };
        let Some(meta) = layer.text_data.clone() else {
            self.status = "Active layer is not a text layer".into();
            return;
        };
        let mut content = String::new();
        if let Some(lines) = meta.get("lines").and_then(|v| v.as_array()) {
            let mut first = true;
            for line in lines {
                if !first {
                    content.push('\n');
                }
                first = false;
                if let Some(segs) = line.as_array() {
                    for seg in segs {
                        if let Some(text) = seg.get("text").and_then(|v| v.as_str()) {
                            content.push_str(text);
                        }
                    }
                }
            }
        }
        self.text.content = content.clone();
        self.text.original_lines = meta.get("lines").cloned();
        self.text.original_content = content;
        self.text.size = meta.get("size").and_then(|v| v.as_f64()).unwrap_or(48.0) as f32;
        if let Some(c) = meta.get("color").and_then(|v| v.as_array()) {
            for i in 0..3 {
                if let Some(n) = c.get(i).and_then(|v| v.as_f64()) {
                    self.text.color[i] = n.clamp(0.0, 255.0) as u8;
                }
            }
        }
        self.text.x = meta.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
        self.text.y = meta.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
        self.text.wrap = meta
            .get("wrap")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite() && *v >= 1.0)
            .map(|v| v as f32);
        let first_seg = meta
            .get("lines")
            .and_then(|v| v.as_array())
            .and_then(|lines| lines.first())
            .and_then(|line| line.as_array())
            .and_then(|segs| segs.first());
        self.text.bold = first_seg
            .and_then(|s| s.get("bold"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.text.italic = first_seg
            .and_then(|s| s.get("italic"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.text.underline = first_seg
            .and_then(|s| s.get("underline"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.text.strike = first_seg
            .and_then(|s| s.get("strike"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.text.font = first_seg
            .and_then(|s| s.get("font"))
            .and_then(|v| v.as_str())
            .filter(|f| !f.trim().is_empty())
            .unwrap_or("Arial")
            .to_string();
        self.text.align = match meta.get("align").and_then(|v| v.as_str()) {
            Some("center") => TextAlign::Center,
            Some("right") => TextAlign::Right,
            _ => TextAlign::Left,
        };
        self.text.editing = Some(id);
        self.text.open = true;
        self.status = "Editing text layer".into();
    }

    /// Stamp RGBA pixels into a layer, clipped to the document. Returns false
    /// when nothing was written - the raster falls entirely outside the canvas,
    /// the source buffer is short, or the grid rejects the write. Callers that
    /// cleared the layer first must roll back on false.
    fn stamp_rgba(&mut self, id: LayerId, x: i64, y: i64, rgba: &[u8], w: i64, h: i64) -> bool {
        if w <= 0 || h <= 0 || rgba.len() < (w * h * 4) as usize {
            return false;
        }
        let (doc_w, doc_h) = (self.doc.width, self.doc.height);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(doc_w);
        let y1 = (y + h).min(doc_h);
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        let cw = x1 - x0;
        let ch = y1 - y0;
        let mut clipped = vec![0u8; (cw * ch * 4) as usize];
        for row in 0..ch {
            let sx = (x0 - x) as usize;
            let sy = (y0 - y + row) as usize;
            let src = (sy * w as usize + sx) * 4;
            let dst = (row * cw * 4) as usize;
            let len = cw as usize * 4;
            clipped[dst..dst + len].copy_from_slice(&rgba[src..src + len]);
        }
        let Some(layer) = self.doc.find_mut(id) else {
            return false;
        };
        layer.grid.write_rect(x0, y0, cw, ch, &clipped).is_ok()
    }

    /// Roll a text commit back after its raster could not be written: restore
    /// the document for an edit, drop the layer for a new one, and report.
    fn rollback_text_stamp(&mut self, id: LayerId, existing: Option<&Document>) {
        match existing {
            Some(before) => self.doc = before.clone(),
            None => {
                self.doc.remove_layer(id);
            }
        }
        self.dirty = true;
        self.status = "Text raster was not written - nothing changed".into();
    }

    #[allow(clippy::too_many_arguments)] // mirrors the text recipe's style fields
    fn text_base_style_matches(
        meta: &serde_json::Value,
        size: f32,
        color: [u8; 3],
        bold: bool,
        italic: bool,
        underline: bool,
        strike: bool,
        font: &str,
    ) -> bool {
        let base_size = meta.get("size").and_then(|v| v.as_f64()).unwrap_or(48.0) as f32;
        let mut base_color = [0u8; 3];
        if let Some(c) = meta.get("color").and_then(|v| v.as_array()) {
            for (i, slot) in base_color.iter_mut().enumerate() {
                *slot = c
                    .get(i)
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .clamp(0.0, 255.0) as u8;
            }
        }
        let seg = meta
            .get("lines")
            .and_then(|v| v.as_array())
            .and_then(|lines| lines.first())
            .and_then(|line| line.as_array())
            .and_then(|segs| segs.first());
        let seg_size = seg
            .and_then(|s| s.get("size"))
            .and_then(|v| v.as_f64())
            .map(|v| v as f32)
            .unwrap_or(base_size);
        let seg_font = seg
            .and_then(|s| s.get("font"))
            .and_then(|v| v.as_str())
            .unwrap_or("Arial");
        (seg_size - size).abs() < 0.01
            && base_color == color
            && seg
                .and_then(|s| s.get("bold"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                == bold
            && seg
                .and_then(|s| s.get("italic"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                == italic
            && seg
                .and_then(|s| s.get("underline"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                == underline
            && seg
                .and_then(|s| s.get("strike"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                == strike
            && seg_font == font
    }

    /// Load the active layer's text recipe into the per-run editor.
    fn open_text_runs(&mut self) {
        // The runs editor is an alternative editor: close the canvas session
        // first so only one text model is ever live.
        self.commit_text_session();
        let id = self.text.editing.unwrap_or(self.active);
        let Some(layer) = self.doc.find(id) else {
            self.status = "Select a text layer first".into();
            return;
        };
        let Some(meta) = layer.text_data.as_ref() else {
            self.status = "Select a text layer first".into();
            return;
        };
        let base_size = meta.get("size").and_then(|v| v.as_f64()).unwrap_or(48.0) as f32;
        let base_colour = meta
            .get("color")
            .and_then(|v| v.as_array())
            .map(|a| {
                [
                    a.first().and_then(|v| v.as_f64()).unwrap_or(20.0) as u8,
                    a.get(1).and_then(|v| v.as_f64()).unwrap_or(20.0) as u8,
                    a.get(2).and_then(|v| v.as_f64()).unwrap_or(20.0) as u8,
                ]
            })
            .unwrap_or([20, 20, 20]);
        let align = match meta.get("align").and_then(|v| v.as_str()) {
            Some("center") => TextAlign::Center,
            Some("right") => TextAlign::Right,
            _ => TextAlign::Left,
        };
        let mut lines: Vec<Vec<TextRunRow>> = Vec::new();
        if let Some(recipe_lines) = meta.get("lines").and_then(|v| v.as_array()) {
            for line in recipe_lines {
                let mut runs = Vec::new();
                if let Some(segs) = line.as_array() {
                    for seg in segs {
                        let text = seg.get("text").and_then(|v| v.as_str()).unwrap_or("");
                        let size = seg
                            .get("size")
                            .and_then(|v| v.as_f64())
                            .map(|v| v as f32)
                            .unwrap_or(base_size)
                            .clamp(1.0, 1000.0);
                        let colour = seg
                            .get("color")
                            .and_then(|v| v.as_array())
                            .map(|a| {
                                [
                                    a.first()
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(base_colour[0] as f64)
                                        as u8,
                                    a.get(1)
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(base_colour[1] as f64)
                                        as u8,
                                    a.get(2)
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(base_colour[2] as f64)
                                        as u8,
                                ]
                            })
                            .unwrap_or(base_colour);
                        runs.push(TextRunRow {
                            text: text.to_string(),
                            size,
                            color: colour,
                            bold: seg.get("bold").and_then(|v| v.as_bool()).unwrap_or(false),
                            italic: seg.get("italic").and_then(|v| v.as_bool()).unwrap_or(false),
                            underline: seg
                                .get("underline")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                            strike: seg.get("strike").and_then(|v| v.as_bool()).unwrap_or(false),
                            font: seg
                                .get("font")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Arial")
                                .to_string(),
                        });
                    }
                }
                if runs.is_empty() {
                    runs.push(TextRunRow {
                        text: String::new(),
                        size: base_size,
                        color: base_colour,
                        bold: false,
                        italic: false,
                        underline: false,
                        strike: false,
                        font: "Arial".into(),
                    });
                }
                lines.push(runs);
            }
        }
        if lines.is_empty() {
            lines.push(vec![TextRunRow {
                text: String::new(),
                size: base_size,
                color: base_colour,
                bold: false,
                italic: false,
                underline: false,
                strike: false,
                font: "Arial".into(),
            }]);
        }
        self.runs = TextRunsDraft {
            open: true,
            layer: Some(id),
            lines,
            base_size,
            base_color: base_colour,
            align,
            wrap: meta.get("wrap").and_then(|v| v.as_f64()).map(|v| v as f32),
            x: meta.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0),
            y: meta.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0),
            restyle_line: 0,
            restyle_from: 0,
            restyle_to: 0,
            restyle_bold: true,
        };
        self.active = id;
        self.text.open = false;
    }

    /// Commit the per-run editor: rich raster + run-preserving recipe.
    fn apply_text_runs(&mut self) {
        let Some(id) = self.runs.layer else {
            return;
        };
        if self.doc.find(id).is_none() {
            self.runs.open = false;
            self.status = "Text layer is gone".into();
            return;
        }
        // One run is always one line: a pasted CR would otherwise be drawn as a
        // missing glyph and written back into the recipe.
        let mut lines = self.runs.lines.clone();
        for line in &mut lines {
            for run in line {
                run.text = run.text.replace('\r', "");
            }
        }
        let base_size = self.runs.base_size;
        let base_colour = self.runs.base_color;
        let align = self.runs.align;
        let wrap = self.runs.wrap;
        let tx = self.runs.x;
        let ty = self.runs.y;
        let styled: Vec<Vec<RunStyle>> = lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|run| RunStyle {
                        text: run.text.clone(),
                        size: run.size,
                        color: run.color,
                        bold: run.bold,
                        italic: run.italic,
                        underline: run.underline,
                        strike: run.strike,
                        font: run.font.clone(),
                    })
                    .collect()
            })
            .collect();
        let content = lines
            .iter()
            .map(|line| line.iter().map(|run| run.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        let Some(mut raster) = rasterize_runs(&styled, align, wrap) else {
            self.status = "Text is empty or could not be rasterized".into();
            return;
        };
        // The runs editor has no rotation control; keep the layer's angle.
        let angle = self
            .doc
            .find(id)
            .and_then(|layer| layer.text_data.as_ref())
            .and_then(|meta| meta.get("angle"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32;
        let unrotated_w = raster.width as f32;
        let unrotated_h = raster.height as f32;
        if angle.abs() > 0.01 {
            raster = Self::rotate_rgba(&raster, angle);
        }
        let before = self.doc.clone();
        if let Some(layer) = self.doc.find_mut(id) {
            layer.grid.clear_allocated();
        }
        let box_w = wrap.unwrap_or(unrotated_w.max(8.0));
        let (sx, sy) = Self::text_stamp_origin(
            tx as f32,
            ty as f32,
            box_w,
            unrotated_h,
            angle,
            raster.width as f32,
            raster.height as f32,
        );
        if !self.stamp_rgba(
            id,
            sx,
            sy,
            &raster.rgba,
            raster.width as i64,
            raster.height as i64,
        ) {
            self.rollback_text_stamp(id, Some(&before));
            return;
        }
        let recipe_lines: Vec<serde_json::Value> = lines
            .iter()
            .map(|line| {
                serde_json::Value::Array(
                    line.iter()
                        .map(|run| {
                            serde_json::json!({
                                "text": run.text,
                                "bold": run.bold,
                                "italic": run.italic,
                                "underline": run.underline,
                                "strike": run.strike,
                                "font": run.font,
                                "size": run.size,
                                "color": [run.color[0], run.color[1], run.color[2]]
                            })
                        })
                        .collect(),
                )
            })
            .collect();
        let align_name = match align {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
        };
        if let Some(layer) = self.doc.find_mut(id) {
            let mut meta = serde_json::json!({
                "lines": recipe_lines,
                "x": tx,
                "y": ty,
                "w": box_w as f64,
                "h": unrotated_h as f64,
                "size": base_size as f64,
                "color": [base_colour[0], base_colour[1], base_colour[2]],
                "align": align_name,
                "angle": angle as f64
            });
            if let Some(w) = wrap {
                meta["wrap"] = serde_json::json!(w);
            }
            layer.text_data = Some(meta);
        }
        let before_bytes = Self::document_snapshot_bytes(&before);
        let after = self.doc.clone();
        let bytes = before_bytes + Self::document_snapshot_bytes(&after);
        self.history.push(HistoryEntry {
            label: "Edit Text Runs".into(),
            bytes,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.runs.open = false;
        self.text.open = false;
        self.status = if content.trim().is_empty() {
            "Text runs cleared".into()
        } else {
            "Text runs updated".into()
        };
    }

    fn apply_style_range(&mut self) {
        let line = self.runs.restyle_line;
        let from = self.runs.restyle_from;
        let to = self.runs.restyle_to;
        let patch = serde_json::json!({"bold": self.runs.restyle_bold});
        let lines: Vec<serde_json::Value> = self
            .runs
            .lines
            .iter()
            .map(|row| {
                serde_json::Value::Array(
                    row.iter()
                        .map(|r| {
                            serde_json::json!({
                                "text": r.text,
                                "size": r.size,
                                "color": [r.color[0], r.color[1], r.color[2]],
                                "bold": r.bold,
                                "italic": r.italic,
                                "underline": r.underline,
                                "strike": r.strike,
                                "font": r.font,
                            })
                        })
                        .collect(),
                )
            })
            .collect();
        let result = match guazzo_core::textspans::restyle_range(
            &serde_json::Value::Array(lines),
            line,
            from,
            to,
            &patch,
        ) {
            Ok(value) => value,
            Err(err) => {
                self.status = format!("Range restyle failed: {err}");
                return;
            }
        };
        let mut parsed: Vec<Vec<TextRunRow>> = Vec::new();
        if let Some(rows) = result.as_array() {
            for row in rows {
                let mut out_row = Vec::new();
                if let Some(segs) = row.as_array() {
                    for seg in segs {
                        let obj = match seg.as_object() {
                            Some(value) => value,
                            None => continue,
                        };
                        let text = obj
                            .get("text")
                            .and_then(|value| value.as_str())
                            .unwrap_or("")
                            .to_string();
                        let size = obj
                            .get("size")
                            .and_then(|value| value.as_f64())
                            .unwrap_or(self.runs.base_size as f64)
                            as f32;
                        let color = match obj.get("color").and_then(|value| value.as_array()) {
                            Some(values) if values.len() >= 3 => [
                                values[0].as_u64().unwrap_or(20) as u8,
                                values[1].as_u64().unwrap_or(20) as u8,
                                values[2].as_u64().unwrap_or(20) as u8,
                            ],
                            _ => self.runs.base_color,
                        };
                        out_row.push(TextRunRow {
                            text,
                            size,
                            color,
                            bold: obj
                                .get("bold")
                                .and_then(|value| value.as_bool())
                                .unwrap_or(false),
                            italic: obj
                                .get("italic")
                                .and_then(|value| value.as_bool())
                                .unwrap_or(false),
                            underline: obj
                                .get("underline")
                                .and_then(|value| value.as_bool())
                                .unwrap_or(false),
                            strike: obj
                                .get("strike")
                                .and_then(|value| value.as_bool())
                                .unwrap_or(false),
                            font: obj
                                .get("font")
                                .and_then(|value| value.as_str())
                                .unwrap_or("Arial")
                                .to_string(),
                        });
                    }
                }
                parsed.push(out_row);
            }
        }
        self.runs.lines = parsed;
        self.apply_text_runs();
    }

    fn apply_text(&mut self) {
        let content = Self::normalize_newlines(&self.text.content);
        let size = self.text.size;
        let color = self.text.color;
        let bold = self.text.bold;
        let italic = self.text.italic;
        let underline = self.text.underline;
        let strike = self.text.strike;
        let font = self.text.font.clone();
        let align = self.text.align;
        let tx = self.text.x;
        let ty = self.text.y;
        let wrap = self.text.wrap.filter(|w| w.is_finite() && *w >= 1.0);
        let prior_meta = self
            .text
            .editing
            .and_then(|id| self.doc.find(id))
            .and_then(|layer| layer.text_data.clone());
        let preserve_lines = prior_meta.as_ref().is_some_and(|meta| {
            content == self.text.original_content
                && self.text.original_lines.is_some()
                && Self::text_base_style_matches(
                    meta, size, color, bold, italic, underline, strike, &font,
                )
        });
        if preserve_lines {
            // The recipe and its rendered pixels already match the dialog. Re-rasterising here
            // would flatten imported per-run styling into one uniform pass without changing the
            // visible result, so an untouched Apply is a true no-op.
            self.status = "Text layer unchanged".into();
            self.text.open = false;
            self.text.editing = None;
            self.text.original_lines = None;
            self.text.original_content.clear();
            return;
        }
        // The dialog has no rotation control, so it keeps the angle the layer
        // already has instead of resetting it to zero.
        let angle = prior_meta
            .as_ref()
            .and_then(|meta| meta.get("angle"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32;
        let Some(mut raster) = rasterize_text(
            &content, size, color, bold, italic, underline, strike, align, &font, wrap,
        ) else {
            self.status = "Text is empty or could not be rasterized".into();
            return;
        };
        let unrotated_w = raster.width as f32;
        let unrotated_h = raster.height as f32;
        if angle.abs() > 0.01 {
            raster = Self::rotate_rgba(&raster, angle);
        }
        let first = content.lines().next().unwrap_or("Text").trim();
        let name = if first.is_empty() {
            "Text".to_string()
        } else {
            first.chars().take(32).collect::<String>()
        };
        let editing = self.text.editing;
        let before = editing.map(|_| self.doc.clone());
        let id = match editing {
            Some(id) if self.doc.find(id).is_some() => {
                if let Some(layer) = self.doc.find_mut(id) {
                    layer.grid.clear_allocated();
                }
                id
            }
            _ => self.doc.add_layer(&name),
        };
        let box_w = wrap.unwrap_or(unrotated_w.max(8.0));
        let (x, y) = Self::text_stamp_origin(
            tx as f32,
            ty as f32,
            box_w,
            unrotated_h,
            angle,
            raster.width as f32,
            raster.height as f32,
        );
        if !self.stamp_rgba(
            id,
            x,
            y,
            &raster.rgba,
            raster.width as i64,
            raster.height as i64,
        ) {
            self.rollback_text_stamp(id, before.as_ref());
            return;
        }
        let lines: Vec<serde_json::Value> = content
            .split('\n')
            .map(|line| {
                serde_json::json!([{
                    "text": line,
                    "bold": bold,
                    "italic": italic,
                    "underline": underline,
                    "strike": strike,
                    "font": font
                }])
            })
            .collect();
        let align_name = match align {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
        };
        if let Some(layer) = self.doc.find_mut(id) {
            let mut meta = serde_json::json!({
                "lines": lines,
                "x": tx,
                "y": ty,
                "w": box_w as f64,
                "h": unrotated_h as f64,
                "size": size as f64,
                "color": [color[0], color[1], color[2]],
                "align": align_name,
                "angle": angle as f64
            });
            if let Some(w) = wrap {
                meta["wrap"] = serde_json::json!(w);
            }
            layer.text_data = Some(meta);
        }
        if let Some(before) = before {
            // Two whole-document clones: budget their tile footprints.
            let before_bytes = Self::document_snapshot_bytes(&before);
            let after = self.doc.clone();
            let bytes = before_bytes + Self::document_snapshot_bytes(&after);
            self.history.push(HistoryEntry {
                label: "Edit Text".into(),
                bytes,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
            self.status = "Text layer updated".into();
        } else {
            let spot = LayerSpot {
                parent: None,
                index: self.doc.layers.len().saturating_sub(1),
            };
            if let Some(layer) = self.doc.find(id).cloned() {
                self.history.push(layer_add_command(&layer, spot));
            }
            self.status = "Text layer created".into();
        }
        self.active = id;
        self.text.open = false;
        self.text.editing = None;
        self.text.original_lines = None;
        self.text.original_content.clear();
        self.dirty = true;
    }
}

fn tool_icon_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Brush => "brush",
        Tool::Eraser => "eraser",
        Tool::Move => "move",
        Tool::PatternStamp => "pattern",
        Tool::ColourReplace => "replace",
        Tool::BgErase => "bgerase",
        Tool::Patch => "patch",
        Tool::Fill => "bucket",
        Tool::Gradient => "gradient",
        Tool::Shape => "frame",
        Tool::Perspective => "transform",
        Tool::Transform => "transform",
        Tool::Crop => "crop",
        Tool::RectSelect => "marquee",
        Tool::EllipseSelect => "ellipse",
        Tool::Lasso => "lasso",
        Tool::Pen => "nib",
        Tool::Wand => "wand",
        Tool::Text => "text",
        Tool::Eyedropper => "eyedropper",
        Tool::Clone => "stamp",
        Tool::Heal => "bandage",
        Tool::Dodge => "dodge",
        Tool::Burn => "burn",
        Tool::Sponge => "sponge",
        Tool::Blur => "blur",
        Tool::Sharpen => "sharpen",
        Tool::Smudge => "smudge",
        Tool::RedEye => "target",
        Tool::MagicErase => "magicerase",
        Tool::Quick => "quickselect",
        Tool::SelectionBrush => "brush",
        Tool::PolyLasso => "polygon",
        Tool::Magnetic => "magnet",
        Tool::Pencil => "pencil",
        Tool::Mixer => "mixer",
        Tool::Sampler => "sampler",
        Tool::Count => "count",
        Tool::Ruler => "ruler",
        Tool::Note => "note",
    }
}

fn draw_tool_icon(ui: &egui::Ui, tool: Tool, rect: egui::Rect) {
    icons_data::draw(
        ui.painter(),
        tool_icon_name(tool),
        rect,
        ui.visuals().text_color(),
    );
}
fn top_menu_button(
    ui: &mut egui::Ui,
    label: &str,
    id: &'static str,
    content: impl FnOnce(&mut egui::Ui),
) {
    let response = ui
        .push_id(egui::Id::new(id), |ui| ui.menu_button(label, content))
        .inner
        .response;
    if response.hovered() {
        let menu_id = egui::containers::menu::SubMenu::id_from_widget_id(response.id);
        let open = egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item);
        if open.is_some() && open != Some(menu_id) {
            egui::containers::menu::MenuState::from_ui(ui, |state, _| {
                state.open_item = Some(menu_id)
            });
        }
    }
}
fn tool_display(tool: Tool) -> (&'static str, &'static str) {
    match tool {
        Tool::Brush => ("B", "Brush"),
        Tool::Eraser => ("E", "Eraser"),
        Tool::Move => ("M", "Move"),
        Tool::PatternStamp => ("Pt", "Pattern Stamp"),
        Tool::ColourReplace => ("Rp", "Colour Replace"),
        Tool::BgErase => ("Bg", "Background Eraser"),
        Tool::Patch => ("Pa", "Patch"),
        Tool::Fill => ("F", "Fill"),
        Tool::Gradient => ("G", "Gradient"),
        Tool::Shape => ("Sh", "Shape"),
        Tool::Perspective => ("Pe", "Perspective"),
        Tool::Transform => ("Tf", "Free Transform"),
        Tool::RectSelect => ("R", "Rectangular Selection"),
        Tool::EllipseSelect => ("O", "Elliptical Selection"),
        Tool::Lasso => ("L", "Lasso"),
        Tool::Pen => ("N", "Pen"),
        Tool::Wand => ("W", "Magic Wand"),
        Tool::Text => ("T", "Text"),
        Tool::Eyedropper => ("I", "Eyedropper"),
        Tool::Clone => ("C", "Clone Stamp"),
        Tool::Heal => ("H", "Heal"),
        Tool::Crop => ("Cr", "Crop"),
        Tool::Dodge => ("D", "Dodge"),
        Tool::Burn => ("U", "Burn"),
        Tool::Sponge => ("Sg", "Sponge"),
        Tool::Blur => ("Bl", "Blur"),
        Tool::Sharpen => ("Sp", "Sharpen"),
        Tool::Smudge => ("Sm", "Smudge"),
        Tool::RedEye => ("Re", "Red Eye"),
        Tool::MagicErase => ("Me", "Magic Eraser"),
        Tool::Quick => ("Q", "Quick Selection"),
        Tool::SelectionBrush => ("Sb", "Selection Brush"),
        Tool::PolyLasso => ("Po", "Polygonal Lasso"),
        Tool::Magnetic => ("Mg", "Magnetic Lasso"),
        Tool::Pencil => ("Pc", "Pencil"),
        Tool::Mixer => ("Mx", "Mixer Brush"),
        Tool::Sampler => ("Sa", "Colour Sampler"),
        Tool::Count => ("Ct", "Count"),
        Tool::Ruler => ("Ru", "Ruler"),
        Tool::Note => ("No", "Note"),
    }
}
impl eframe::App for GuazzoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // egui reports stylus/touch force only on raw Touch events. A mouse
        // has no force value, so the Pressure option stays at 1.0 for it.
        if self.brush_pressure {
            let force = ctx.input(|i| {
                i.events.iter().rev().find_map(|event| match event {
                    egui::Event::Touch {
                        force: Some(f),
                        phase: egui::TouchPhase::Start | egui::TouchPhase::Move,
                        ..
                    } => Some(*f),
                    _ => None,
                })
            });
            if let Some(f) = force {
                self.stylus_pressure = f.clamp(0.0, 1.0);
            }
        }
        if self.brush_airbrush && self.airbrush_pos.is_some() {
            self.tick_airbrush(Instant::now());
        }
        if self.doc.find(self.active).is_none() {
            if let Some(id) = self.doc.all_layers().last().copied() {
                self.active = id;
            }
        }
        // Roll the caret-field registry before deciding who owns the keyboard.
        self.rotate_text_fields();
        // A live text editor owns the keyboard: TextEdit must see every key
        // before any global shortcut runs.
        let typing = self.text_editing(ctx);
        if self.text_session.is_some() && self.tool != Tool::Text {
            self.commit_text_session();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Tab) && i.modifiers.command) {
            self.overview_open = !self.overview_open;
            self.overview_dirty = true;
        }
        self.handle_global_shortcuts(ctx, typing);

        if self.dirty {
            self.refresh_texture(ctx);
            self.dirty = false;
            self.autosave.note_edit(now_ms());
        }
        self.refresh_transform_preview(ctx);
        if self.autosave.next_at().is_some_and(|at| now_ms() >= at) && self.autosave.fire(now_ms())
        {
            self.save_autosave();
            self.autosave.finish();
        }
        if self.autosave.next_at().is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for path in dropped {
            self.open_path(path);
        }

        egui::TopBottomPanel::top("menubar").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                top_menu_button(ui, "File", "menu_file", |ui| {
                    if ui.button("New").clicked() {
                        self.new_document();
                        ui.close();
                    }
                    if ui.button("New Tab").clicked() {
                        self.add_tab();
                        ui.close();
                    }
                    if ui.button("Close Tab").clicked() {
                        let index = self.tab_index;
                        self.close_tab(index);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Open…").clicked() {
                        self.open_project();
                        ui.close();
                    }
                    if ui.button("Save").clicked() {
                        self.save_project();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Import Image…").clicked() {
                        self.import_image();
                        ui.close();
                    }
                    if ui.button("Import PSD…").clicked() {
                        self.import_psd();
                        ui.close();
                    }
                    if ui.button("Export PNG…").clicked() {
                        self.export_png();
                        ui.close();
                    }
                    if ui.button("Export JPEG…").clicked() {
                        self.export_jpeg();
                        ui.close();
                    }
                    if ui.button("Export WebP…").clicked() {
                        self.export_webp();
                        ui.close();
                    }
                    if ui.button("Export PSD…").clicked() {
                        self.export_psd();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                top_menu_button(ui, "Edit", "menu_edit", |ui| {
                    if ui
                        .add_enabled(self.history.can_undo(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        self.undo();
                        ui.close();
                    }
                    if ui
                        .add_enabled(self.history.can_redo(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        self.redo();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Cut").clicked() {
                        self.cut_pixels();
                        ui.close();
                    }
                    if ui.button("Copy").clicked() {
                        self.copy_pixels(false);
                        ui.close();
                    }
                    if ui.button("Copy Merged").clicked() {
                        self.copy_pixels(true);
                        ui.close();
                    }
                    if ui.button("Paste").clicked() {
                        self.paste_pixels();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Select All").clicked() {
                        self.select_all();
                        ui.close();
                    }
                    if ui.button("Deselect").clicked() {
                        self.deselect();
                        ui.close();
                    }
                    if ui.button("Invert Selection").clicked() {
                        self.invert_selection();
                        ui.close();
                    }
                    if ui.button("Delete Selection").clicked() {
                        self.delete_selection();
                        ui.close();
                    }
                });
                top_menu_button(ui, "Select", "menu_select", |ui| {
                    if ui.button("All").clicked() {
                        self.select_all();
                        ui.close();
                    }
                    if ui.button("Deselect").clicked() {
                        self.deselect();
                        ui.close();
                    }
                    if ui.button("Inverse").clicked() {
                        self.invert_selection();
                        ui.close();
                    }
                    ui.separator();
                    ui.menu_button("Modify", |ui| {
                        for action in [
                            SelectModify::Expand,
                            SelectModify::Contract,
                            SelectModify::Feather,
                            SelectModify::Smooth,
                            SelectModify::Border,
                        ] {
                            if ui.button(action.label()).clicked() {
                                self.open_select_modify(action);
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    for action in [
                        SelectModify::Grow,
                        SelectModify::Similar,
                        SelectModify::ColorRange,
                        SelectModify::Refine,
                    ] {
                        if ui.button(action.label()).clicked() {
                            self.open_select_modify(action);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui
                        .selectable_label(self.quick_mask, "Quick Mask")
                        .on_hover_text("Q — paint the selection itself")
                        .clicked()
                    {
                        self.toggle_quick_mask();
                        ui.close();
                    }
                });
                top_menu_button(ui, "Layer", "menu_layer", |ui| {
                    if ui.button("Add Pixel Layer").clicked() {
                        self.add_pixel_layer();
                        ui.close();
                    }
                    if ui.button("Add White Background").clicked() {
                        self.add_white_background();
                        ui.close();
                    }
                    ui.menu_button("New Fill Layer", |ui| {
                        if ui.button("Solid").clicked() {
                            self.open_fill_dialog(FillLayerKind::Solid);
                            ui.close();
                        }
                        if ui.button("Gradient").clicked() {
                            self.open_fill_dialog(FillLayerKind::Gradient);
                            ui.close();
                        }
                        if ui.button("Pattern").clicked() {
                            self.open_fill_dialog(FillLayerKind::Pattern);
                            ui.close();
                        }
                    });
                    if ui.button("Duplicate Layer").clicked() {
                        self.duplicate_layer();
                        ui.close();
                    }
                    if ui.button("Merge Down").clicked() {
                        self.merge_down();
                        ui.close();
                    }
                    if ui.button("Flatten Image").clicked() {
                        self.flatten_image();
                        ui.close();
                    }
                    ui.menu_button("Adjustment Layer", |ui| {
                        for kind in AdjustKind::ALL {
                            if ui.button(kind.label()).clicked() {
                                self.add_adjustment_layer(kind.id());
                                ui.close();
                            }
                        }
                    });
                    if ui.button("Layer Effects…").clicked() {
                        self.open_effects();
                        ui.close();
                    }
                    ui.menu_button("Mask", |ui| {
                        let can_from_selection = self.doc.selection.is_some()
                            && self.doc.find(self.active).is_some_and(|l| l.mask.is_none());
                        if ui
                            .add_enabled(
                                can_from_selection,
                                egui::Button::new("Add Mask from Selection"),
                            )
                            .clicked()
                        {
                            self.add_layer_mask(true);
                            ui.close();
                        }
                        let can_bake = self
                            .doc
                            .find(self.active)
                            .is_some_and(|l| l.kind == LayerKind::Pixel && l.mask.is_some());
                        if ui
                            .add_enabled(can_bake, egui::Button::new("Apply/Bake Layer Mask"))
                            .clicked()
                        {
                            self.apply_layer_mask();
                            ui.close();
                        }
                        let can_delete =
                            self.doc.find(self.active).is_some_and(|l| l.mask.is_some());
                        if ui
                            .add_enabled(can_delete, egui::Button::new("Delete Layer Mask"))
                            .clicked()
                        {
                            self.delete_layer_mask();
                            ui.close();
                        }
                    });
                    let can_smart = self.doc.find(self.active).is_some_and(|l| {
                        l.kind == LayerKind::Pixel && l.smart.is_none() && l.text_data.is_none()
                    });
                    if ui
                        .add_enabled(can_smart, egui::Button::new("Convert to Smart Object"))
                        .clicked()
                    {
                        self.convert_to_smart_object();
                        ui.close();
                    }
                    let is_smart = self
                        .doc
                        .find(self.active)
                        .is_some_and(|l| l.smart.is_some());
                    if ui
                        .add_enabled(is_smart, egui::Button::new("Rasterize Smart Object"))
                        .clicked()
                    {
                        self.rasterize_smart_object();
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            is_smart,
                            egui::Button::new("Replace Smart Object Contents…"),
                        )
                        .clicked()
                    {
                        self.replace_smart_contents();
                        ui.close();
                    }
                    let has_type = self
                        .doc
                        .find(self.active)
                        .is_some_and(|l| l.text_data.is_some());
                    if ui
                        .add_enabled(has_type, egui::Button::new("Rasterize Type"))
                        .clicked()
                    {
                        self.rasterize_type();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("New Group").clicked() {
                        self.new_group();
                        ui.close();
                    }
                    if ui.button("Group Layers").clicked() {
                        self.group_selected_layer();
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            self.doc
                                .find(self.active)
                                .is_some_and(|l| l.kind == LayerKind::Group)
                                && self.doc.layer_count() > 1,
                            egui::Button::new("Ungroup"),
                        )
                        .clicked()
                    {
                        self.ungroup_selected_layer();
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            self.doc.layer_count() > 1,
                            egui::Button::new("Delete Layer"),
                        )
                        .clicked()
                    {
                        self.delete_layer();
                        ui.close();
                    }
                    if ui.button("Raise Layer").clicked() {
                        self.move_layer(1);
                        ui.close();
                    }
                    if ui.button("Lower Layer").clicked() {
                        self.move_layer(-1);
                        ui.close();
                    }
                });
                top_menu_button(ui, "Image", "menu_image", |ui| {
                    if ui.button("Image Size…").clicked() {
                        self.open_resize(false);
                        ui.close();
                    }
                    if ui.button("Canvas Size…").clicked() {
                        self.open_resize(true);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Rotate 90° CW").clicked() {
                        self.rotate_document(1);
                        ui.close();
                    }
                    if ui.button("Rotate 90° CCW").clicked() {
                        self.rotate_document(-1);
                        ui.close();
                    }
                    if ui.button("Rotate 180°").clicked() {
                        self.rotate_document(0);
                        ui.close();
                    }
                    if ui.button("Flip Horizontal").clicked() {
                        self.flip_document("horizontal");
                        ui.close();
                    }
                    if ui.button("Flip Vertical").clicked() {
                        self.flip_document("vertical");
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Crop to Selection").clicked() {
                        self.crop_to_selection();
                        ui.close();
                    }
                    if ui.button("Trim Transparent Edges").clicked() {
                        self.trim_document();
                        ui.close();
                    }
                });
                top_menu_button(ui, "Filter", "menu_filter", |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, |ui| filter_menu(ui, &mut self.filter_dialog));
                });
                top_menu_button(ui, "View", "menu_view", |ui| {
                    if ui.button("Tab Overview").clicked() {
                        self.overview_requested();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Fit").clicked() {
                        self.zoom = 1.0;
                        self.pan = egui::Vec2::ZERO;
                        ui.close();
                    }
                    if ui.button("Zoom In").clicked() {
                        self.zoom = (self.zoom * 1.25).clamp(0.05, 32.0);
                        ui.close();
                    }
                    if ui.button("Zoom Out").clicked() {
                        self.zoom = (self.zoom / 1.25).clamp(0.05, 32.0);
                        ui.close();
                    }
                });
                top_menu_button(ui, "Help", "menu_help", |ui| {
                    ui.label("Guazzo — Rust rewrite");
                    ui.label("Offline image editor");
                });
            });
        });

        egui::TopBottomPanel::top("tabbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mut switch_to = None;
                let mut close = None;
                for i in 0..self.tabs.len() {
                    let mut label = self.tab_label(i);
                    if label.chars().count() > 18 {
                        label = label.chars().take(17).collect::<String>() + "…";
                    }
                    if ui.selectable_label(i == self.tab_index, label).clicked() {
                        switch_to = Some(i);
                    }
                    if self.tabs.len() > 1 && ui.small_button("×").clicked() {
                        close = Some(i);
                    }
                    ui.separator();
                }
                if ui.button("+").clicked() {
                    self.add_tab();
                }
                if ui
                    .button("Overview")
                    .on_hover_text("Show all open tabs (Ctrl+Tab)")
                    .clicked()
                {
                    self.overview_requested();
                }
                if let Some(i) = switch_to {
                    self.switch_tab(i);
                }
                if let Some(i) = close {
                    self.close_tab(i);
                }
            });
        });

        egui::SidePanel::left("tool_rail")
            .resizable(false)
            .exact_width(if self.rail_compact { 40.0 } else { 70.0 })
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                if ui
                    .button(if self.rail_compact { ">" } else { "<" })
                    .on_hover_text("Toggle compact tool rail")
                    .clicked()
                {
                    self.rail_compact = !self.rail_compact;
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("tool_rail_scroll")
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(2.0);
                            let tools = [
                                Tool::Brush,
                                Tool::Pencil,
                                Tool::Mixer,
                                Tool::Sampler,
                                Tool::Count,
                                Tool::Ruler,
                                Tool::Note,
                                Tool::Eraser,
                                Tool::MagicErase,
                                Tool::Move,
                                Tool::PatternStamp,
                                Tool::ColourReplace,
                                Tool::BgErase,
                                Tool::Patch,
                                Tool::Fill,
                                Tool::Gradient,
                                Tool::Shape,
                                Tool::Perspective,
                                Tool::Transform,
                                Tool::Crop,
                                Tool::RectSelect,
                                Tool::EllipseSelect,
                                Tool::Lasso,
                                Tool::PolyLasso,
                                Tool::Magnetic,
                                Tool::Pen,
                                Tool::Wand,
                                Tool::Quick,
                                Tool::SelectionBrush,
                                Tool::Text,
                                Tool::Eyedropper,
                                Tool::Clone,
                                Tool::Heal,
                                Tool::Dodge,
                                Tool::Burn,
                                Tool::Sponge,
                                Tool::Blur,
                                Tool::Sharpen,
                                Tool::Smudge,
                                Tool::RedEye,
                            ];
                            let cols = if self.rail_compact { 1 } else { 2 };
                            for chunk in tools.chunks(cols) {
                                ui.horizontal(|ui| {
                                    for tool in chunk {
                                        let (_, name) = tool_display(*tool);
                                        let (rect, response) = ui.allocate_exact_size(
                                            egui::vec2(26.0, 26.0),
                                            egui::Sense::click(),
                                        );
                                        if self.tool == *tool {
                                            ui.painter().rect_filled(
                                                rect,
                                                3.0,
                                                egui::Color32::from_rgb(58, 98, 150),
                                            );
                                        } else if response.hovered() {
                                            ui.painter().rect_filled(
                                                rect,
                                                3.0,
                                                egui::Color32::from_rgb(48, 52, 58),
                                            );
                                        }
                                        draw_tool_icon(ui, *tool, rect);
                                        let response = response.on_hover_text(name);
                                        if response.clicked() {
                                            self.tool = *tool;
                                            self.toolbar_page = 0;
                                        }
                                    }
                                });
                            }
                            ui.separator();
                            if ui
                                .selectable_label(self.quick_mask, "QM")
                                .on_hover_text("Quick Mask - paint the selection itself")
                                .clicked()
                            {
                                self.toggle_quick_mask();
                            }
                            ui.separator();
                            ui.label("FG");
                            ui.color_edit_button_srgb(&mut self.color);
                            ui.label("BG");
                            ui.color_edit_button_srgb(&mut self.color2);
                        });
                    });
            });
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let full = ui.available_rect_before_wrap();
                let nav_width = 64.0;
                // Reserve an explicit right-hand slice for the pager so the
                // buttons can never be overlapped or clipped by the controls.
                let nav_rect = egui::Rect::from_min_max(
                    egui::pos2(full.max.x - nav_width, full.min.y),
                    full.max,
                );
                let controls_rect = egui::Rect::from_min_max(
                    full.min,
                    egui::pos2(full.max.x - nav_width, full.max.y),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(controls_rect), |ui| {
                    ui.set_clip_rect(controls_rect);
                    ui.set_width(controls_rect.width());
                    ui.horizontal(|ui| self.toolbar_controls(ui, self.toolbar_page));
                });
                // Own Ui pinned to nav_rect; left-to-right puts '<' then '>'.
                ui.scope_builder(egui::UiBuilder::new().max_rect(nav_rect), |ui| {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(self.toolbar_page > 0, egui::Button::new("<"))
                            .on_hover_text("Previous tool options page")
                            .clicked()
                        {
                            self.toolbar_page = self.toolbar_page.saturating_sub(1).clamp(0, 1);
                        }
                        if ui
                            .add_enabled(self.toolbar_page < 1, egui::Button::new(">"))
                            .on_hover_text("Next tool options page")
                            .clicked()
                        {
                            self.toolbar_page = (self.toolbar_page + 1).clamp(0, 1);
                        }
                    });
                });
            });
        });

        // The toolbar edits the shared text draft; push it into the live
        // canvas session so B/I/U/S, size, colour and alignment are not lost.
        self.sync_text_session_style();

        egui::SidePanel::right("panels")
            .default_width(286.0)
            .min_width(200.0)
            .max_width(380.0)
            .show(ctx, |ui| {
                let right_panel_rect = ui.max_rect();
                egui::ScrollArea::both()
                    .id_salt("right_panel_stack")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // One composite per repaint, shared by the histogram and
                        // the Info colour readout.
                        let composite = self.doc.composite().ok();
                        // The dock is laid out before the canvas, so derive the
                        // canvas rect from panel geometry instead of reading a
                        // value the canvas would write later in this frame.
                        let mut canvas_bounds = ctx.available_rect();
                        canvas_bounds.max.x = right_panel_rect.min.x;
                        if let Some(status) =
                            egui::containers::panel::PanelState::load(ctx, egui::Id::new("status"))
                        {
                            canvas_bounds.max.y = status.rect.min.y;
                        }
                        let canvas_bounds = canvas_bounds.shrink(8.0);
                        self.info_pointer = pointer_to_doc(
                            ctx.input(|i| i.pointer.hover_pos()),
                            canvas_bounds,
                            self.zoom,
                            self.pan,
                            self.doc.width,
                            self.doc.height,
                        );
                        // Panels are reorderable: drag a header title to move
                        // that panel. Open/closed state is keyed by panel kind, so
                        // reordering keeps every header exactly as it was.
                        let order = self.panel_order.clone();
                        let mut header_rects: Vec<(PanelKind, egui::Rect)> = Vec::new();
                        for kind in order {
                            let id = ui.make_persistent_id(("dock_panel", kind));
                            let state =
                                egui::collapsing_header::CollapsingState::load_with_default_open(
                                    ui.ctx(),
                                    id,
                                    kind.default_open(),
                                );
                            // The title is its own handle: a click toggles the
                            // panel, a press-and-drag reorders it in the dock.
                            let mut label_clicked = false;
                            let mut header = state.show_header(ui, |ui| {
                                // Keep the row full width so the drop indicator
                                // and hover highlight span the whole dock.
                                ui.set_min_width(ui.available_width());
                                let response = ui
                                    .add(
                                        egui::Label::new(kind.label())
                                            .selectable(false)
                                            .sense(egui::Sense::click_and_drag()),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::Default)
                                    .on_hover_text("Click to open or close, drag to reorder");
                                if response.clicked() {
                                    label_clicked = true;
                                }
                                response
                            });
                            if label_clicked {
                                header.toggle();
                            }
                            let (_, header_row, _) = header.body(|ui| {
                                self.dock_panel_body(ui, ctx, composite.as_deref(), kind)
                            });
                            header_rects.push((kind, header_row.response.rect));
                            if header_row.inner.drag_started() {
                                self.panel_drag = Some(kind);
                            }
                        }
                        self.panel_follow_drag(ui, &header_rects);
                    });
            });
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "{} × {} · {} layer(s)",
                    self.doc.width,
                    self.doc.height,
                    self.doc.all_layers().len()
                ));
                ui.separator();
                ui.label(&self.status);
                if let Some(path) = &self.file {
                    ui.separator();
                    ui.label(path.file_name().and_then(|s| s.to_str()).unwrap_or(""));
                }
            });
        });

        let mut adjust_open = self.adjust.open;
        let mut fx_open = self.fx_open;
        let mut apply = false;
        let mut close = false;
        egui::Window::new("Layer Effects")
            .open(&mut fx_open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.checkbox(&mut self.fx_shadow, "Drop Shadow");
                ui.add_enabled_ui(self.fx_shadow, |ui| {
                    ui.add(egui::Slider::new(&mut self.fx_size, 0.0..=60.0).text("Size"));
                    ui.add(egui::Slider::new(&mut self.fx_distance, 0.0..=100.0).text("Distance"));
                    ui.add(egui::Slider::new(&mut self.fx_angle, -180.0..=180.0).text("Angle"));
                    ui.add(egui::Slider::new(&mut self.fx_opacity, 0.0..=100.0).text("Opacity"));
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_stroke, "Stroke");
                ui.add_enabled_ui(self.fx_stroke, |ui| {
                    ui.add(egui::Slider::new(&mut self.fx_stroke_size, 0.0..=50.0).text("Size"));
                    ui.add(
                        egui::Slider::new(&mut self.fx_stroke_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_stroke_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_glow, "Outer Glow");
                ui.add_enabled_ui(self.fx_glow, |ui| {
                    ui.add(egui::Slider::new(&mut self.fx_glow_size, 0.0..=60.0).text("Size"));
                    ui.add(
                        egui::Slider::new(&mut self.fx_glow_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_glow_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_fill, "Colour Overlay");
                ui.add_enabled_ui(self.fx_fill, |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.fx_fill_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_fill_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_grad, "Gradient Overlay");
                ui.add_enabled_ui(self.fx_grad, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("From");
                        ui.color_edit_button_srgb(&mut self.fx_grad_color1);
                        ui.label("To");
                        ui.color_edit_button_srgb(&mut self.fx_grad_color2);
                    });
                    ui.add(
                        egui::Slider::new(&mut self.fx_grad_angle, -180.0..=180.0).text("Angle"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_grad_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.checkbox(&mut self.fx_grad_reverse, "Reverse");
                });
                ui.separator();
                ui.checkbox(&mut self.fx_inner_shadow, "Inner Shadow");
                ui.add_enabled_ui(self.fx_inner_shadow, |ui| {
                    ui.add(egui::Slider::new(&mut self.fx_inner_size, 0.0..=60.0).text("Size"));
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_distance, 0.0..=100.0)
                            .text("Distance"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_angle, -180.0..=180.0).text("Angle"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_inner_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_inner_glow, "Inner Glow");
                ui.add_enabled_ui(self.fx_inner_glow, |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_glow_size, 0.0..=60.0).text("Size"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_glow_choke, 0.0..=100.0).text("Choke"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_glow_opacity, 0.0..=100.0)
                            .text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_inner_glow_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_bevel, "Bevel");
                ui.add_enabled_ui(self.fx_bevel, |ui| {
                    ui.add(egui::Slider::new(&mut self.fx_bevel_size, 0.0..=60.0).text("Size"));
                    ui.add(
                        egui::Slider::new(&mut self.fx_bevel_angle, -180.0..=180.0).text("Angle"),
                    );
                    ui.checkbox(&mut self.fx_bevel_down, "Down");
                    ui.horizontal(|ui| {
                        ui.label("Highlight");
                        ui.color_edit_button_srgb(&mut self.fx_bevel_highlight);
                    });
                    ui.add(
                        egui::Slider::new(&mut self.fx_bevel_highlight_opacity, 0.0..=100.0)
                            .text("Highlight opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Shadow");
                        ui.color_edit_button_srgb(&mut self.fx_bevel_shadow);
                    });
                    ui.add(
                        egui::Slider::new(&mut self.fx_bevel_shadow_opacity, 0.0..=100.0)
                            .text("Shadow opacity"),
                    );
                });
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        apply = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        self.fx_open = fx_open;
        if apply {
            self.apply_effects();
        }
        if close {
            self.fx_open = false;
        }

        let mut load_lut = false;
        egui::Window::new("Adjust")
            .open(&mut adjust_open)
            .resizable(false)
            .default_width(380.0)
            .min_width(340.0)
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                let a = &mut self.adjust;
                ui.label("Kind");
                egui::ComboBox::from_id_salt("adjust_kind")
                    .selected_text(a.kind.label())
                    .show_ui(ui, |ui| {
                        for kind in AdjustKind::ALL {
                            ui.selectable_value(&mut a.kind, kind, kind.label());
                        }
                    });
                match a.kind {
                    AdjustKind::BrightnessContrast => {
                        ui.add(
                            egui::Slider::new(&mut a.brightness, -100.0..=100.0).text("Brightness"),
                        );
                        ui.add(egui::Slider::new(&mut a.contrast, -100.0..=100.0).text("Contrast"));
                    }
                    AdjustKind::Levels => {
                        ui.add(egui::Slider::new(&mut a.in_black, 0.0..=254.0).text("Input black"));
                        ui.add(egui::Slider::new(&mut a.in_white, 1.0..=255.0).text("Input white"));
                        ui.add(egui::Slider::new(&mut a.gamma, 0.1..=10.0).text("Gamma"));
                    }
                    AdjustKind::Curves => {
                        let names = ["Shadows", "Darks", "Midtones", "Lights", "Highlights"];
                        for (i, name) in names.iter().enumerate() {
                            ui.add(egui::Slider::new(&mut a.curve[i], 0.0..=255.0).text(*name));
                        }
                    }
                    AdjustKind::Exposure => {
                        ui.add(egui::Slider::new(&mut a.exposure, -5.0..=5.0).text("Stops"));
                    }
                    AdjustKind::Vibrance => {
                        ui.add(egui::Slider::new(&mut a.vibrance, -100.0..=100.0).text("Vibrance"));
                    }
                    AdjustKind::HueSat => {
                        ui.add(egui::Slider::new(&mut a.hue, -180.0..=180.0).text("Hue"));
                        ui.add(
                            egui::Slider::new(&mut a.saturation, -100.0..=100.0).text("Saturation"),
                        );
                        ui.add(
                            egui::Slider::new(&mut a.lightness, -100.0..=100.0).text("Lightness"),
                        );
                    }
                    AdjustKind::ColorBalance => {
                        let labels = ["Shadows", "Midtones", "Highlights"];
                        for (row, label) in labels.iter().enumerate() {
                            ui.label(*label);
                            ui.horizontal(|ui| {
                                for (c, ch) in ["R", "G", "B"].iter().enumerate() {
                                    ui.add(
                                        egui::Slider::new(&mut a.balance[row][c], -100.0..=100.0)
                                            .text(*ch),
                                    );
                                }
                            });
                        }
                        ui.checkbox(&mut a.preserve_balance, "Preserve luminosity");
                    }
                    AdjustKind::BlackWhite => {
                        let labels = ["Red", "Yellow", "Green", "Cyan", "Blue", "Magenta"];
                        for (i, label) in labels.iter().enumerate() {
                            ui.add(
                                egui::Slider::new(&mut a.bw_weights[i], 0.0..=300.0).text(*label),
                            );
                        }
                        ui.checkbox(&mut a.bw_tint_on, "Tint");
                        if a.bw_tint_on {
                            ui.color_edit_button_srgb(&mut a.bw_tint);
                        }
                    }
                    AdjustKind::PhotoFilter => {
                        ui.color_edit_button_srgb(&mut a.pf_color);
                        ui.add(egui::Slider::new(&mut a.pf_density, 0.0..=100.0).text("Density"));
                        ui.checkbox(&mut a.pf_preserve, "Preserve luminosity");
                    }
                    AdjustKind::Invert => {
                        ui.label("Inverts every colour channel.");
                    }
                    AdjustKind::Posterize => {
                        ui.add(egui::Slider::new(&mut a.posterize, 2.0..=32.0).text("Levels"));
                    }
                    AdjustKind::Threshold => {
                        ui.add(egui::Slider::new(&mut a.threshold, 0.0..=255.0).text("Threshold"));
                    }
                    AdjustKind::Desaturate => {
                        ui.label("Converts the layer to greyscale.");
                    }
                    AdjustKind::GradientMap => {
                        for (i, label) in ["Black", "Mid", "White"].iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(*label);
                                ui.color_edit_button_srgb(&mut a.grad_colors[i]);
                            });
                        }
                    }
                    AdjustKind::ChannelMixer => {
                        ui.checkbox(&mut a.monochrome, "Monochrome");
                        let labels = ["Red", "Green", "Blue"];
                        for (row, label) in labels.iter().enumerate() {
                            ui.label(*label);
                            ui.horizontal(|ui| {
                                for (c, ch) in ["R", "G", "B"].iter().enumerate() {
                                    ui.add(
                                        egui::Slider::new(&mut a.mixer[row][c], -200.0..=200.0)
                                            .text(*ch),
                                    );
                                }
                                ui.add(
                                    egui::Slider::new(&mut a.mixer_constant[row], -100.0..=100.0)
                                        .text("K"),
                                );
                            });
                        }
                        if a.monochrome {
                            ui.horizontal(|ui| {
                                for (c, ch) in ["R", "G", "B"].iter().enumerate() {
                                    ui.add(
                                        egui::Slider::new(&mut a.gray_mix[c], -200.0..=200.0)
                                            .text(*ch),
                                    );
                                }
                            });
                        }
                    }
                    AdjustKind::SelectiveColour => {
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut a.selective.mode,
                                SelectiveMode::Relative,
                                "Relative",
                            );
                            ui.selectable_value(
                                &mut a.selective.mode,
                                SelectiveMode::Absolute,
                                "Absolute",
                            );
                        });
                        egui::ComboBox::from_label("Range")
                            .selected_text(SELECTIVE_RANGES[a.sel_range].label())
                            .show_ui(ui, |ui| {
                                for (i, range) in SELECTIVE_RANGES.iter().enumerate() {
                                    ui.selectable_value(&mut a.sel_range, i, range.label());
                                }
                            });
                        let row = &mut a.selective.ranges[a.sel_range];
                        ui.horizontal(|ui| {
                            ui.add(egui::Slider::new(&mut row.c, -100.0..=100.0).text("Cyan"));
                            ui.add(egui::Slider::new(&mut row.m, -100.0..=100.0).text("Magenta"));
                        });
                        ui.horizontal(|ui| {
                            ui.add(egui::Slider::new(&mut row.y, -100.0..=100.0).text("Yellow"));
                            ui.add(egui::Slider::new(&mut row.k, -100.0..=100.0).text("Black"));
                        });
                    }
                    AdjustKind::ColorLookup => {
                        match &a.lut {
                            Some(t) => {
                                ui.label(format!("{} ({}³)", t.name, t.size));
                                if ui.button("Clear").clicked() {
                                    a.lut = None;
                                }
                            }
                            None => {
                                ui.label("No 3D LUT loaded.");
                            }
                        }
                        if ui.button("Load .cube…").clicked() {
                            load_lut = true;
                        }
                    }
                }
                if ui.button("Apply").clicked() {
                    self.apply_adjustment();
                }
            });
        if load_lut {
            self.load_lut();
        }
        if adjust_open {
            self.preview_adjustment_layer();
        } else {
            self.cancel_adjust_preview();
        }
        self.adjust.open = adjust_open;

        let mut brush_settings_open = self.brush_settings_open;
        egui::Window::new("Brush Settings")
            .open(&mut brush_settings_open)
            .movable(true)
            .resizable(true)
            .default_width(340.0)
            .min_width(300.0)
            .show(ctx, |ui| {
                ui.set_min_width(300.0);
                self.refresh_brush_preview(ctx);
                match self.brush_preview_tex.as_ref() {
                    Some(texture) => {
                        ui.image((texture.id(), egui::vec2(300.0, 64.0)))
                            .on_hover_text("Stroke preview");
                    }
                    None => {
                        ui.label("Preview unavailable");
                    }
                }
                ui.separator();
                self.brush_settings_panel(ui);
            });
        self.apply_brush_settings_open(brush_settings_open);

        if let Some(mut dialog) = self.filter_dialog {
            if let Some(spec) = FILTER_SPECS.get(dialog.spec) {
                let mut open = true;
                let mut apply = false;
                let mut cancel = false;
                egui::Window::new(format!("Filter — {}", spec.label))
                    .open(&mut open)
                    .resizable(false)
                    .default_width(340.0)
                    .min_width(320.0)
                    .show(ctx, |ui| {
                        ui.set_min_width(300.0);
                        if spec.max > spec.min {
                            ui.add(
                                egui::Slider::new(&mut dialog.amount, spec.min..=spec.max)
                                    .step_by(if spec.op == FilterOp::Polar { 1.0 } else { 0.0 })
                                    .text("Amount"),
                            );
                            ui.label(spec.value_label(dialog.amount));
                        } else {
                            ui.label("This filter has no options.");
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Apply").clicked() {
                                apply = true;
                            }
                            if ui.button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                    });
                if apply {
                    self.apply_filter_spec(dialog.spec, dialog.amount);
                    self.filter_dialog = None;
                } else if open && !cancel {
                    self.filter_dialog = Some(dialog);
                } else {
                    self.filter_dialog = None;
                }
            } else {
                self.filter_dialog = None;
            }
        }

        if self.fill_dialog.open {
            let mut dialog = self.fill_dialog.clone();
            let mut open = true;
            let mut apply = false;
            egui::Window::new("New Fill Layer")
                .open(&mut open)
                .resizable(false)
                .default_width(320.0)
                .show(ctx, |ui| {
                    egui::ComboBox::from_id_salt("fill_layer_kind")
                        .selected_text(match dialog.kind {
                            FillLayerKind::Solid => "Solid",
                            FillLayerKind::Gradient => "Gradient",
                            FillLayerKind::Pattern => "Pattern",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dialog.kind, FillLayerKind::Solid, "Solid");
                            ui.selectable_value(
                                &mut dialog.kind,
                                FillLayerKind::Gradient,
                                "Gradient",
                            );
                            ui.selectable_value(
                                &mut dialog.kind,
                                FillLayerKind::Pattern,
                                "Pattern",
                            );
                        });
                    match dialog.kind {
                        FillLayerKind::Solid => {
                            ui.label("Colour");
                            ui.color_edit_button_srgb(&mut dialog.color);
                        }
                        FillLayerKind::Gradient => {
                            ui.add(
                                egui::Slider::new(&mut dialog.gradient.angle, 0.0..=360.0)
                                    .text("angle"),
                            );
                            let mut radial = dialog.gradient.kind == FillGradientType::Radial;
                            if ui.checkbox(&mut radial, "radial").changed() {
                                dialog.gradient.kind = if radial {
                                    FillGradientType::Radial
                                } else {
                                    FillGradientType::Linear
                                };
                            }
                            for (i, stop) in dialog.gradient.stops.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(format!("stop {}", i + 1));
                                    ui.color_edit_button_srgb(&mut stop.color);
                                    ui.add(
                                        egui::DragValue::new(&mut stop.at)
                                            .range(0.0..=1.0)
                                            .speed(0.01),
                                    );
                                });
                            }
                        }
                        FillLayerKind::Pattern => {
                            egui::ComboBox::from_id_salt("fill_pattern_kind")
                                .selected_text(match dialog.pattern.kind {
                                    FillPatternKind::Checker => "Checker",
                                    FillPatternKind::Stripes => "Stripes",
                                    FillPatternKind::Dots => "Dots",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut dialog.pattern.kind,
                                        FillPatternKind::Checker,
                                        "Checker",
                                    );
                                    ui.selectable_value(
                                        &mut dialog.pattern.kind,
                                        FillPatternKind::Stripes,
                                        "Stripes",
                                    );
                                    ui.selectable_value(
                                        &mut dialog.pattern.kind,
                                        FillPatternKind::Dots,
                                        "Dots",
                                    );
                                });
                            ui.add(
                                egui::Slider::new(&mut dialog.pattern.size, 2..=128).text("tile"),
                            );
                            ui.horizontal(|ui| {
                                ui.color_edit_button_srgb(&mut dialog.pattern.color_a);
                                ui.color_edit_button_srgb(&mut dialog.pattern.color_b);
                            });
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            dialog.open = false;
                        }
                    });
                });
            if !open {
                dialog.open = false;
            }
            if apply {
                self.fill_dialog = dialog;
                self.add_fill_layer();
            } else {
                self.fill_dialog = dialog;
            }
        }

        if self.select_ui.open {
            let mut window_open = true;
            let action = self.select_ui.action;
            let mut amount = self.select_ui.amount;
            let mut tolerance = self.select_ui.tolerance;
            let mut colour = self.select_ui.colour;
            let mut feather = self.select_ui.feather;
            let mut out_below = self.select_ui.out_below;
            let mut in_above = self.select_ui.in_above;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new(action.label())
                .open(&mut window_open)
                .resizable(false)
                .default_width(300.0)
                .show(ctx, |ui| {
                    if matches!(
                        action,
                        SelectModify::Grow | SelectModify::Similar | SelectModify::ColorRange
                    ) {
                        ui.add(
                            egui::Slider::new(&mut tolerance, 0.0..=200.0)
                                .text("Tolerance / fuzziness"),
                        );
                        if action == SelectModify::ColorRange {
                            ui.horizontal(|ui| {
                                ui.label("Colour");
                                ui.color_edit_button_srgb(&mut colour);
                            });
                        }
                    } else if action == SelectModify::Refine {
                        ui.add(
                            egui::Slider::new(&mut amount, 1.0..=200.0).text("Edge radius (px)"),
                        );
                        ui.add(egui::Slider::new(&mut feather, 0.0..=64.0).text("Feather (px)"));
                        ui.add(egui::Slider::new(&mut out_below, 0.0..=255.0).text("Out below"));
                        ui.add(egui::Slider::new(&mut in_above, 0.0..=255.0).text("In above"));
                    } else {
                        ui.add(egui::Slider::new(&mut amount, 1.0..=200.0).text(
                            if action == SelectModify::Feather {
                                "Radius (px)"
                            } else {
                                "Amount (px)"
                            },
                        ));
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if cancel {
                window_open = false;
            }
            self.select_ui.open = window_open;
            self.select_ui.action = action;
            self.select_ui.amount = amount;
            self.select_ui.tolerance = tolerance;
            self.select_ui.colour = colour;
            self.select_ui.feather = feather;
            self.select_ui.out_below = out_below;
            self.select_ui.in_above = in_above;
            if apply {
                self.apply_select_modify();
            }
        }

        if self.new_open {
            let mut open = true;
            let mut create = false;
            let presets = builtin_presets();
            let selected = presets
                .get(self.new_preset)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "Custom".into());
            egui::Window::new("New Document")
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    egui::ComboBox::from_id_salt("new_preset")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for (i, preset) in presets.iter().enumerate() {
                                if ui
                                    .selectable_label(self.new_preset == i, &preset.name)
                                    .clicked()
                                {
                                    self.new_preset = i;
                                    let [w, h] = dimensions_to_pixels(
                                        preset.w,
                                        preset.h,
                                        preset.unit,
                                        preset.dpi,
                                        16_384.0,
                                    );
                                    self.new_w = w;
                                    self.new_h = h;
                                }
                            }
                            if ui
                                .selectable_label(self.new_preset >= presets.len(), "Custom")
                                .clicked()
                            {
                                self.new_preset = presets.len();
                            }
                        });
                    ui.horizontal(|ui| {
                        ui.label("Width");
                        let w = ui.add(
                            egui::DragValue::new(&mut self.new_w)
                                .range(1..=16_384)
                                .suffix(" px"),
                        );
                        ui.label("Height");
                        let h = ui.add(
                            egui::DragValue::new(&mut self.new_h)
                                .range(1..=16_384)
                                .suffix(" px"),
                        );
                        if w.changed() || h.changed() {
                            self.new_preset = presets.len();
                        }
                    });
                    ui.checkbox(&mut self.new_white, "White background");
                    ui.label(format!("{} × {} px", self.new_w, self.new_h));
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() {
                            create = true;
                        }
                        if ui.button("Cancel").clicked() {
                            self.new_open = false;
                        }
                    });
                });
            if create {
                self.create_new_document();
            }
            if !open {
                self.new_open = false;
            }
        }

        if self.resize_open {
            let mut open = true;
            let mut apply = false;
            egui::Window::new(if self.resize_canvas {
                "Canvas Size"
            } else {
                "Image Size"
            })
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Width");
                    ui.add(egui::DragValue::new(&mut self.resize_w).range(1..=16384));
                    ui.label("Height");
                    ui.add(egui::DragValue::new(&mut self.resize_h).range(1..=16384));
                });
                if self.resize_canvas {
                    egui::ComboBox::from_id_salt("anchor")
                        .selected_text(match self.resize_anchor {
                            0 => "Top left",
                            1 => "Top",
                            2 => "Top right",
                            3 => "Left",
                            4 => "Center",
                            5 => "Right",
                            6 => "Bottom left",
                            7 => "Bottom",
                            _ => "Bottom right",
                        })
                        .show_ui(ui, |ui| {
                            for (i, name) in [
                                "Top left",
                                "Top",
                                "Top right",
                                "Left",
                                "Center",
                                "Right",
                                "Bottom left",
                                "Bottom",
                                "Bottom right",
                            ]
                            .iter()
                            .enumerate()
                            {
                                ui.selectable_value(&mut self.resize_anchor, i, *name);
                            }
                        });
                }
                ui.separator();
                ui.checkbox(&mut self.fx_fill, "Colour Overlay");
                ui.add_enabled_ui(self.fx_fill, |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.fx_fill_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_fill_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_grad, "Gradient Overlay");
                ui.add_enabled_ui(self.fx_grad, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("From");
                        ui.color_edit_button_srgb(&mut self.fx_grad_color1);
                        ui.label("To");
                        ui.color_edit_button_srgb(&mut self.fx_grad_color2);
                    });
                    ui.add(
                        egui::Slider::new(&mut self.fx_grad_angle, -180.0..=180.0).text("Angle"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_grad_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.checkbox(&mut self.fx_grad_reverse, "Reverse");
                });
                ui.separator();
                ui.checkbox(&mut self.fx_inner_shadow, "Inner Shadow");
                ui.add_enabled_ui(self.fx_inner_shadow, |ui| {
                    ui.add(egui::Slider::new(&mut self.fx_inner_size, 0.0..=60.0).text("Size"));
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_distance, 0.0..=100.0)
                            .text("Distance"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_angle, -180.0..=180.0).text("Angle"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_opacity, 0.0..=100.0).text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_inner_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_inner_glow, "Inner Glow");
                ui.add_enabled_ui(self.fx_inner_glow, |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_glow_size, 0.0..=60.0).text("Size"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_glow_choke, 0.0..=100.0).text("Choke"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.fx_inner_glow_opacity, 0.0..=100.0)
                            .text("Opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Colour");
                        ui.color_edit_button_srgb(&mut self.fx_inner_glow_color);
                    });
                });
                ui.separator();
                ui.checkbox(&mut self.fx_bevel, "Bevel");
                ui.add_enabled_ui(self.fx_bevel, |ui| {
                    ui.add(egui::Slider::new(&mut self.fx_bevel_size, 0.0..=60.0).text("Size"));
                    ui.add(
                        egui::Slider::new(&mut self.fx_bevel_angle, -180.0..=180.0).text("Angle"),
                    );
                    ui.checkbox(&mut self.fx_bevel_down, "Down");
                    ui.horizontal(|ui| {
                        ui.label("Highlight");
                        ui.color_edit_button_srgb(&mut self.fx_bevel_highlight);
                    });
                    ui.add(
                        egui::Slider::new(&mut self.fx_bevel_highlight_opacity, 0.0..=100.0)
                            .text("Highlight opacity"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Shadow");
                        ui.color_edit_button_srgb(&mut self.fx_bevel_shadow);
                    });
                    ui.add(
                        egui::Slider::new(&mut self.fx_bevel_shadow_opacity, 0.0..=100.0)
                            .text("Shadow opacity"),
                    );
                });
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        self.resize_open = false;
                    }
                });
            });
            if apply {
                self.apply_resize();
            }
            if !open {
                self.resize_open = false;
            }
        }

        let mut text_open = self.text.open;
        let mut apply_text = false;
        let mut cancel_text = false;
        let mut want_runs = false;
        if let Some(index) = self.note_open {
            let mut open = true;
            let mut close = false;
            egui::Window::new(format!("Note {}", index + 1))
                .open(&mut open)
                .resizable(true)
                .default_width(260.0)
                .show(ctx, |ui| {
                    close = self.note_editor_ui(ui, index);
                });
            if close || !open {
                self.note_open = None;
                self.note_draft.clear();
            }
        }

        egui::Window::new("Text Tool")
            .open(&mut text_open)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(format!("Position {:.0}, {:.0}", self.text.x, self.text.y));
                let dialog_field = ui.add(
                    egui::TextEdit::multiline(&mut self.text.content)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("Type text"),
                );
                self.register_text_field(dialog_field.id);
                ui.horizontal(|ui| {
                    ui.label("Size");
                    ui.add(egui::Slider::new(&mut self.text.size, 6.0..=400.0));
                    ui.color_edit_button_srgb(&mut self.text.color);
                });
                ui.horizontal(|ui| {
                    let mut wrapped = self.text.wrap.is_some();
                    if ui.checkbox(&mut wrapped, "Wrap").changed() {
                        self.text.wrap = if wrapped { Some(320.0) } else { None };
                    }
                    if let Some(width) = self.text.wrap.as_mut() {
                        ui.add(
                            egui::DragValue::new(width)
                                .speed(2.0)
                                .range(20.0..=8000.0)
                                .suffix(" px"),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Font");
                    let current = self.text.font.clone();
                    let mut chosen = current.clone();
                    egui::ComboBox::from_id_salt("text_font")
                        .selected_text(current.clone())
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for family in text_tool::font_families() {
                                ui.selectable_value(&mut chosen, family.clone(), family);
                            }
                        });
                    if chosen != current {
                        self.text.font = chosen;
                    }
                    if ui
                        .button("Load font…")
                        .on_hover_text("Load a .ttf, .otf, .woff or .woff2 file as a text family (session only)")
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Font files", &["ttf", "otf", "woff", "woff2"])
                            .pick_file()
                        {
                            let loaded = std::fs::read(&path)
                                .map_err(|e| e.to_string())
                                .and_then(text_tool::load_font);
                            match loaded {
                                Ok(family) => {
                                    self.text.font = family.clone();
                                    self.status = format!("Loaded font {family}");
                                }
                                Err(error) => {
                                    self.status = format!("Font load failed: {error}");
                                }
                            }
                        }
                    }
                    ui.checkbox(&mut self.text.bold, "Bold");
                    ui.checkbox(&mut self.text.italic, "Italic");
                    ui.checkbox(&mut self.text.underline, "Underline");
                    ui.checkbox(&mut self.text.strike, "Strike");
                });
                if self.text.editing.is_some()
                    && self
                        .doc
                        .find(self.text.editing.unwrap_or(0))
                        .is_some_and(|layer| layer.text_data.is_some())
                    && ui
                        .button("Edit runs…")
                        .on_hover_text("Edit per-run text and emphasis")
                        .clicked()
                {
                    want_runs = true;
                }
                ui.horizontal(|ui| {
                    ui.label("Align");
                    egui::ComboBox::from_id_salt("text_align")
                        .selected_text(match self.text.align {
                            TextAlign::Left => "Left",
                            TextAlign::Center => "Center",
                            TextAlign::Right => "Right",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.text.align, TextAlign::Left, "Left");
                            ui.selectable_value(&mut self.text.align, TextAlign::Center, "Center");
                            ui.selectable_value(&mut self.text.align, TextAlign::Right, "Right");
                        });
                });
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        apply_text = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_text = true;
                    }
                });
            });
        if want_runs {
            self.open_text_runs();
            text_open = false;
        }
        if cancel_text {
            text_open = false;
        }
        if apply_text {
            self.apply_text();
        } else {
            self.text.open = text_open;
        }

        if self.runs.open {
            let mut open = true;
            let mut apply_runs = false;
            let mut cancel_runs = false;
            let mut add_line = false;
            let mut restyle = false;
            let mut remove_run: Option<(usize, usize)> = None;
            // Collected here because the run loop holds a borrow of the rows.
            let mut run_field_ids: Vec<egui::Id> = Vec::new();
            egui::Window::new("Text Runs")
                .open(&mut open)
                .resizable(true)
                .default_width(820.0)
                .show(ctx, |ui| {
                    ui.label(
                        "Per-run text and styling. Apply renders the layer and updates the recipe.",
                    );
                    egui::ScrollArea::vertical()
                        .max_height(430.0)
                        .show(ui, |ui| {
                            for (li, line) in self.runs.lines.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(format!("Line {}", li + 1));
                                    if ui.button("+ run").clicked() {
                                        line.push(TextRunRow {
                                            text: String::new(),
                                            size: self.runs.base_size,
                                            color: self.runs.base_color,
                                            bold: false,
                                            italic: false,
                                            underline: false,
                                            strike: false,
                                            font: "Arial".into(),
                                        });
                                    }
                                });
                                for (ri, run) in line.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        let run_field = ui.add(
                                            egui::TextEdit::singleline(&mut run.text)
                                                .desired_width(120.0)
                                                .hint_text("run text"),
                                        );
                                        run_field_ids.push(run_field.id);
                                        ui.add(
                                            egui::DragValue::new(&mut run.size)
                                                .speed(0.5)
                                                .range(1.0..=1000.0)
                                                .suffix(" px"),
                                        );
                                        ui.color_edit_button_srgb(&mut run.color);
                                        ui.checkbox(&mut run.bold, "B");
                                        ui.checkbox(&mut run.italic, "I");
                                        ui.checkbox(&mut run.underline, "U");
                                        ui.checkbox(&mut run.strike, "S");
                                        let current = run.font.clone();
                                        let mut chosen = current.clone();
                                        egui::ComboBox::from_id_salt(("run_font", li, ri))
                                            .selected_text(current.clone())
                                            .width(110.0)
                                            .show_ui(ui, |ui| {
                                                for family in text_tool::font_families() {
                                                    ui.selectable_value(
                                                        &mut chosen,
                                                        family.clone(),
                                                        family,
                                                    );
                                                }
                                            });
                                        if chosen != current {
                                            run.font = chosen;
                                        }
                                        if ui.button("−").on_hover_text("Remove run").clicked() {
                                            remove_run = Some((li, ri));
                                        }
                                    });
                                }
                                ui.separator();
                            }
                        });
                    if let Some((li, ri)) = remove_run {
                        if self.runs.lines.get(li).is_some_and(|l| l.len() > 1) {
                            self.runs.lines[li].remove(ri);
                        } else if self.runs.lines.len() > 1 {
                            self.runs.lines.remove(li);
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Restyle characters");
                        ui.add(
                            egui::DragValue::new(&mut self.runs.restyle_line)
                                .prefix("line ")
                                .range(0..=1000),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.runs.restyle_from)
                                .prefix("from ")
                                .range(0..=10000),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.runs.restyle_to)
                                .prefix("to ")
                                .range(0..=10000),
                        );
                        ui.checkbox(&mut self.runs.restyle_bold, "bold");
                        if ui.button("Restyle range").clicked() {
                            restyle = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("+ line").clicked() {
                            add_line = true;
                        }
                        if ui.button("Apply").clicked() {
                            apply_runs = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel_runs = true;
                        }
                    });
                });
            for id in run_field_ids {
                self.register_text_field(id);
            }
            if add_line {
                let colour = self.runs.base_color;
                let size = self.runs.base_size;
                self.runs.lines.push(vec![TextRunRow {
                    text: String::new(),
                    size,
                    color: colour,
                    bold: false,
                    italic: false,
                    underline: false,
                    strike: false,
                    font: "Arial".into(),
                }]);
            }
            if restyle {
                self.apply_style_range();
            } else if apply_runs {
                self.apply_text_runs();
            } else if cancel_runs {
                self.runs.open = false;
            } else {
                self.runs.open = open;
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            let available = ui.available_size();
            let (response, painter) = ui.allocate_painter(available, egui::Sense::click_and_drag());
            let bounds = response.rect;
            // While a canvas text session is live the canvas menu stays
            // closed: its Delete/Cut actions would hit the layer being typed
            // into instead of the text.
            if self.text_session.is_none() {
                response.context_menu(|ui| {
                    if ui
                        .add_enabled(self.history.can_undo(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        self.undo();
                        ui.close();
                    }
                    if ui
                        .add_enabled(self.history.can_redo(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        self.redo();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Cut").clicked() {
                        self.cut_pixels();
                        ui.close();
                    }
                    if ui.button("Copy").clicked() {
                        self.copy_pixels(false);
                        ui.close();
                    }
                    if ui.button("Copy Merged").clicked() {
                        self.copy_pixels(true);
                        ui.close();
                    }
                    if ui.button("Paste").clicked() {
                        self.paste_pixels();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Select All").clicked() {
                        self.select_all();
                        ui.close();
                    }
                    if ui.button("Deselect").clicked() {
                        self.deselect();
                        ui.close();
                    }
                    if ui.button("Delete").clicked() {
                        self.delete_selection();
                        ui.close();
                    }
                });
            }
            painter.rect_filled(bounds, 0.0, egui::Color32::from_gray(40));

            let dw = self.doc.width as f32;
            let dh = self.doc.height as f32;
            let fit = ((bounds.width() - 32.0) / dw)
                .min((bounds.height() - 32.0) / dh)
                .clamp(0.01, 8.0);
            if response.hovered() {
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                if scroll != 0.0 {
                    self.zoom = (self.zoom * (1.0 + scroll * 0.0015)).clamp(0.05, 32.0);
                }
                if ui.input(|i| i.pointer.middle_down()) {
                    self.pan += ui.input(|i| i.pointer.delta());
                }
            }
            let scale = (fit * self.zoom).clamp(0.005, 32.0);
            let size = egui::vec2(dw * scale, dh * scale);
            let canvas = egui::Rect::from_center_size(bounds.center() + self.pan, size);
            painter.rect_filled(canvas, 0.0, egui::Color32::WHITE);

            let shown_texture = if self.transform_box.is_some() {
                self.transform_preview_tex
                    .as_ref()
                    .or(self.texture.as_ref())
            } else {
                self.texture.as_ref()
            };
            if let Some(texture) = shown_texture {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                painter.image(texture.id(), canvas, uv, egui::Color32::WHITE);
            }
            painter.rect_stroke(
                canvas,
                0.0,
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(90)),
                egui::StrokeKind::Outside,
            );

            if let Some(mut session) = self.text_session.take() {
                let accent = egui::Color32::from_rgb(90, 160, 255);
                // Measure with the same rasterizer the commit uses so the box
                // tracks the text: point text grows both ways, paragraph text
                // keeps its wrap width and grows downwards.
                let measured = measure_text(
                    &session.text,
                    session.size,
                    session.bold,
                    session.italic,
                    session.underline,
                    session.strike,
                    session.align,
                    &session.font,
                    session.wrap.filter(|w| w.is_finite() && *w >= 1.0),
                );
                let (content_w, content_h) = measured
                    .map(|(w, h)| (w.ceil(), h.ceil()))
                    .unwrap_or((0.0, 0.0));
                if let Some(wrap) = session.wrap {
                    session.w = wrap.max(8.0);
                    session.h = content_h.max(session.size * 1.4);
                } else {
                    session.w = (content_w + 4.0).max(session.size * 1.5);
                    session.h = (content_h + 4.0).max(session.size * 1.4);
                }
                let center = canvas.min
                    + egui::vec2(
                        (session.x + session.w * 0.5) * scale,
                        (session.y + session.h * 0.5) * scale,
                    );
                // Handles sit on the box itself; the editable overlay only
                // gets a minimum size so it stays clickable at low zoom.
                let box_size =
                    egui::vec2((session.w * scale).max(2.0), (session.h * scale).max(2.0));
                let overlay_size = egui::vec2(box_size.x.max(28.0), box_size.y.max(18.0));
                let overlay = egui::Rect::from_center_size(center, overlay_size);
                session.overlay_rect = Some(overlay);

                // The outline and handles follow the committed angle.
                let rot = session.angle.to_radians();
                let (cr, sr) = (rot.cos(), rot.sin());
                let corner = |dx: f32, dy: f32| {
                    egui::pos2(center.x + dx * cr - dy * sr, center.y + dx * sr + dy * cr)
                };
                let (hw, hh) = (box_size.x * 0.5, box_size.y * 0.5);
                let pts = [
                    corner(-hw, -hh),
                    corner(hw, -hh),
                    corner(hw, hh),
                    corner(-hw, hh),
                ];
                for i in 0..4 {
                    painter.line_segment(
                        [pts[i], pts[(i + 1) % 4]],
                        egui::Stroke::new(1.4_f32, accent),
                    );
                }
                for p in pts {
                    painter.rect_filled(
                        egui::Rect::from_center_size(p, egui::vec2(6.0, 6.0)),
                        1.0,
                        accent,
                    );
                }
                painter.circle_filled(corner(0.0, -hh - 18.0), 4.0, accent);

                // Transparent multiline editor over the box. It owns the caret,
                // selection, clipboard and IME; the frame is hidden so only the
                // text shows. Enter commits, Shift+Enter inserts a newline.
                //
                // The overlay lays text out with the session's own family (the
                // bytes are registered with egui once), so a system font looks
                // the same live and after commit. egui still cannot synthesize
                // Bold, so Bold only appears on commit; Italic, Underline and
                // Strikeout preview.
                let rotated = Self::text_overlay_is_rotated(&session);
                let font_family = self.overlay_font_family(ctx, &session.font);
                let size_pt = (session.size * scale).clamp(4.0, 3000.0);
                let wrap_pt = if session.wrap.is_some() {
                    (session.w.max(8.0) * scale).max(8.0)
                } else {
                    ((content_w + 8.0) * scale).max(16.0)
                };
                // A rotated session draws its own raster preview and caret, so
                // the TextEdit keeps the same layout but shows nothing.
                let ink = if rotated {
                    egui::Color32::TRANSPARENT
                } else {
                    egui::Color32::from_rgb(session.color[0], session.color[1], session.color[2])
                };
                let align = session.align;
                let italic = session.italic;
                let underline = session.underline;
                let strike = session.strike;
                let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
                    let mut job = egui::text::LayoutJob {
                        halign: match align {
                            TextAlign::Left => egui::Align::LEFT,
                            TextAlign::Center => egui::Align::Center,
                            TextAlign::Right => egui::Align::RIGHT,
                        },
                        wrap: egui::text::TextWrapping {
                            max_width: wrap_pt,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let mut format = egui::TextFormat {
                        font_id: egui::FontId::new(size_pt, font_family.clone()),
                        color: ink,
                        italics: italic,
                        ..Default::default()
                    };
                    let rule = egui::Stroke::new((size_pt / 14.0).max(1.0), ink);
                    if underline {
                        format.underline = rule;
                    }
                    if strike {
                        format.strikethrough = rule;
                    }
                    job.append(buf.as_str(), 0.0, format);
                    ui.fonts(|f| f.layout_job(job))
                };
                let editor = egui::TextEdit::multiline(&mut session.text)
                    .id(Self::text_overlay_id())
                    .frame(false)
                    .margin(egui::Margin::ZERO)
                    .desired_width(overlay_size.x)
                    .desired_rows(1)
                    .return_key(egui::KeyboardShortcut::new(
                        egui::Modifiers::SHIFT,
                        egui::Key::Enter,
                    ))
                    .hint_text("Type text")
                    .layouter(&mut layouter);
                // Top-left layout, not ui.put: justified/centred layout would
                // shift the live text away from the box it edits.
                let output = ui
                    .scope(|ui| {
                        if rotated {
                            // Hide the axis-aligned caret and selection: the
                            // rotated caret is drawn by hand below.
                            let visuals = ui.visuals_mut();
                            visuals.selection.bg_fill = egui::Color32::TRANSPARENT;
                            visuals.selection.stroke = egui::Stroke::NONE;
                            visuals.text_cursor.stroke = egui::Stroke::NONE;
                        }
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(overlay)
                                .layout(egui::Layout::top_down(egui::Align::LEFT)),
                            |ui| editor.show(ui),
                        )
                        .inner
                    })
                    .inner;
                let caret_char = output.cursor_range.map(|range| range.primary.index);
                let response = output.response;
                // A rotated session cannot show its text through the
                // axis-aligned TextEdit, so the visible text is rasterized with
                // the same rasterize_runs call the commit uses and drawn on a
                // rotated mesh, with a hand-drawn caret.
                if rotated {
                    let key = Self::rotation_preview_key(&session);
                    if self.rot_preview_key.as_ref() != Some(&key) {
                        let styled = Self::session_styled_lines(&session, session.size);
                        match rasterize_runs(&styled, session.align, session.wrap) {
                            Some(raster) => {
                                let image = egui::ColorImage::from_rgba_unmultiplied(
                                    [raster.width, raster.height],
                                    &raster.rgba,
                                );
                                if let Some(mut tex) = self.rot_preview_tex.take() {
                                    tex.set(image, egui::TextureOptions::LINEAR);
                                    self.rot_preview_tex = Some(tex);
                                } else {
                                    self.rot_preview_tex = Some(ctx.load_texture(
                                        "canvas_text_rot_preview",
                                        image,
                                        egui::TextureOptions::LINEAR,
                                    ));
                                }
                                self.rot_preview_size = (raster.width, raster.height);
                                self.rot_preview_key = Some(key);
                            }
                            None => {
                                self.rot_preview_key = Some(key);
                                self.rot_preview_size = (0, 0);
                            }
                        }
                    }
                    let (raster_w, raster_h) = (
                        self.rot_preview_size.0 as f32,
                        self.rot_preview_size.1 as f32,
                    );
                    // Same centre the commit stamps around: the unrotated
                    // raster is centred in the box, then rotated. Empty text
                    // has no raster yet, so fall back to a caret-sized box so
                    // the caret is still visible while typing.
                    let (caret_w, caret_h) = if raster_w > 0.0 && raster_h > 0.0 {
                        (raster_w, raster_h)
                    } else {
                        (8.0, (session.size * 1.4).max(8.0))
                    };
                    let box_w = session.wrap.unwrap_or(caret_w.max(8.0));
                    let center = canvas.min
                        + egui::vec2(
                            (session.x + box_w * 0.5) * scale,
                            (session.y + caret_h * 0.5) * scale,
                        );
                    if raster_w > 0.0 && raster_h > 0.0 {
                        if let Some(tex) = &self.rot_preview_tex {
                            Self::draw_rotated_text(
                                &painter,
                                tex,
                                (raster_w, raster_h),
                                center,
                                scale,
                                session.angle,
                            );
                        }
                    }
                    if let Some(index) = caret_char {
                        let plain = Self::normalize_newlines(&session.text);
                        if let Some((cx, cy, ch)) = text_tool::caret_position(
                            &plain,
                            session.size,
                            session.bold,
                            session.italic,
                            session.underline,
                            session.strike,
                            session.align,
                            &session.font,
                            session.wrap,
                            index,
                        ) {
                            let rot = session.angle.to_radians();
                            let (cr, sr) = (rot.cos(), rot.sin());
                            let point = |dx: f32, dy: f32| {
                                egui::pos2(
                                    center.x + (dx * cr - dy * sr) * scale,
                                    center.y + (dx * sr + dy * cr) * scale,
                                )
                            };
                            let top = point(cx - caret_w * 0.5, cy - caret_h * 0.5);
                            let bottom = point(cx - caret_w * 0.5, cy + ch - caret_h * 0.5);
                            painter.line_segment([top, bottom], egui::Stroke::new(1.5_f32, accent));
                        }
                    }
                }
                // Ask for focus when the session starts, then only reclaim it
                // when nothing else owns the keyboard *and* the previous owner
                // was the overlay itself. An Escape that egui cleared from the
                // font field must not hand the overlay the keyboard, because
                // that would cancel the in-progress text.
                if !session.focus_requested {
                    response.request_focus();
                    session.focus_requested = true;
                } else if !response.has_focus()
                    && Self::text_overlay_should_reclaim(
                        ctx,
                        self.last_focused_id,
                        Self::text_overlay_id(),
                    )
                {
                    response.request_focus();
                }
                // Enter and Escape belong to the canvas editor only, and only
                // while no menu or popup owns them. egui clears the text
                // edit's focus on Escape before this frame runs, so the
                // remembered focus is what keeps Escape working.
                let editor_focused = Self::text_overlay_focused(&session, &response);
                let enter = Self::text_commit_requested(ctx, editor_focused);
                let escape = Self::text_cancel_requested(ctx, editor_focused);
                // Drag bookkeeping must run before the release handler later
                // this frame, which reads the drag to tell a handle gesture
                // from a plain click-outside.
                let (primary_down, any_released) =
                    ctx.input(|i| (i.pointer.primary_down(), i.pointer.any_released()));
                let delta = ctx.input(|i| i.pointer.delta());
                let pointer = ctx.input(|i| i.pointer.interact_pos()).map(|pos| {
                    (
                        (pos.x - canvas.min.x) / scale,
                        (pos.y - canvas.min.y) / scale,
                    )
                });
                Self::step_text_drag(
                    &mut session,
                    delta,
                    scale,
                    pointer,
                    primary_down,
                    any_released,
                );
                // Remember today's focus for the next frame's Escape/Enter.
                session.had_focus = response.has_focus();
                self.text_session = Some(session);
                if escape {
                    self.cancel_text_session();
                } else if enter {
                    self.commit_text_session();
                }
            }
            if let (Some(a), Some(b)) = (self.sel_anchor, self.sel_current) {
                if self.tool == Tool::Lasso {
                    for pair in self.lasso.windows(2) {
                        let p0 = canvas.min
                            + egui::vec2(pair[0][0] as f32 * scale, pair[0][1] as f32 * scale);
                        let p1 = canvas.min
                            + egui::vec2(pair[1][0] as f32 * scale, pair[1][1] as f32 * scale);
                        painter.line_segment(
                            [p0, p1],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0, 160, 255)),
                        );
                    }
                } else {
                    let x = a.0.min(b.0);
                    let y = a.1.min(b.1);
                    let w = (a.0 - b.0).abs();
                    let h = (a.1 - b.1).abs();
                    let rect = egui::Rect::from_min_size(
                        canvas.min + egui::vec2(x * scale, y * scale),
                        egui::vec2(w * scale, h * scale),
                    );
                    if self.tool == Tool::EllipseSelect {
                        painter.circle_stroke(
                            rect.center(),
                            rect.width().max(rect.height()) / 2.0,
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0, 160, 255)),
                        );
                    } else {
                        painter.rect_stroke(
                            rect,
                            0.0,
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0, 160, 255)),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }

            if !self.poly_points.is_empty() {
                let stroke = egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 190, 40));
                let mut screen: Vec<egui::Pos2> = self
                    .poly_points
                    .iter()
                    .map(|p| canvas.min + egui::vec2(p[0] as f32 * scale, p[1] as f32 * scale))
                    .collect();
                if let Some((cx, cy)) = self.poly_cursor {
                    screen.push(canvas.min + egui::vec2(cx * scale, cy * scale));
                }
                for pair in screen.windows(2) {
                    painter.line_segment([pair[0], pair[1]], stroke);
                }
                for p in &screen {
                    painter.circle_filled(*p, 3.0, egui::Color32::from_rgb(255, 190, 40));
                }
            }

            if !self.magnetic_points.is_empty() {
                let stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(80, 220, 160));
                let screen: Vec<egui::Pos2> = self
                    .magnetic_points
                    .iter()
                    .map(|p| canvas.min + egui::vec2(p[0] as f32 * scale, p[1] as f32 * scale))
                    .collect();
                for pair in screen.windows(2) {
                    painter.line_segment([pair[0], pair[1]], stroke);
                }
            }

            if !self.pen_anchors.is_empty() {
                let pts = flatten_path(&self.pen_anchors, false, 12, true);
                let stroke = egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 190, 40));
                let screen: Vec<egui::Pos2> = pts
                    .iter()
                    .map(|p| canvas.min + egui::vec2(p[0] as f32 * scale, p[1] as f32 * scale))
                    .collect();
                for pair in screen.windows(2) {
                    painter.line_segment([pair[0], pair[1]], stroke);
                }
                for a in &self.pen_anchors {
                    let p = canvas.min + egui::vec2(a.x as f32 * scale, a.y as f32 * scale);
                    painter.rect_filled(
                        egui::Rect::from_center_size(p, egui::vec2(8.0, 8.0)),
                        0.0,
                        egui::Color32::from_rgb(255, 190, 40),
                    );
                }
            }

            if let Some(quad) = self.persp_quad {
                let stroke = egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 190, 40));
                for i in 0..4 {
                    let a = quad[i];
                    let b = quad[(i + 1) % 4];
                    painter.line_segment(
                        [
                            canvas.min + egui::vec2(a[0] as f32 * scale, a[1] as f32 * scale),
                            canvas.min + egui::vec2(b[0] as f32 * scale, b[1] as f32 * scale),
                        ],
                        stroke,
                    );
                    painter.rect_filled(
                        egui::Rect::from_center_size(
                            canvas.min + egui::vec2(a[0] as f32 * scale, a[1] as f32 * scale),
                            egui::vec2(10.0, 10.0),
                        ),
                        0.0,
                        egui::Color32::from_rgb(255, 190, 40),
                    );
                }
            }

            if let (Some((x0, y0)), Some((x1, y1))) = (self.shape_drag, self.shape_to) {
                let stroke = egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(0, 160, 255));
                let p0 = canvas.min + egui::vec2(x0 * scale, y0 * scale);
                let p1 = canvas.min + egui::vec2(x1 * scale, y1 * scale);
                if self.shape_kind == ShapeKind::Line {
                    painter.line_segment([p0, p1], stroke);
                } else {
                    painter.rect_stroke(
                        egui::Rect::from_two_pos(p0, p1),
                        0.0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }

            if let (Some((x0, y0)), Some((x1, y1))) = (self.gradient_from, self.gradient_to) {
                let p0 = canvas.min + egui::vec2(x0 * scale, y0 * scale);
                let p1 = canvas.min + egui::vec2(x1 * scale, y1 * scale);
                painter.line_segment(
                    [p0, p1],
                    egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(0, 160, 255)),
                );
                painter.circle_filled(p0, 3.5, egui::Color32::WHITE);
                painter.circle_filled(p1, 3.5, egui::Color32::BLACK);
            }

            if let Some([x, y, w, h]) = self.crop_rect {
                let crop = egui::Rect::from_min_size(
                    canvas.min + egui::vec2(x * scale, y * scale),
                    egui::vec2(w * scale, h * scale),
                );
                let dim = egui::Color32::from_black_alpha(110);
                let full = canvas;
                if crop.top() > full.top() {
                    painter.rect_filled(
                        egui::Rect::from_min_max(full.min, egui::pos2(full.max.x, crop.top())),
                        0.0,
                        dim,
                    );
                }
                if crop.bottom() < full.bottom() {
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(full.min.x, crop.bottom()), full.max),
                        0.0,
                        dim,
                    );
                }
                if crop.left() > full.left() {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(full.min.x, crop.top()),
                            egui::pos2(crop.left(), crop.bottom()),
                        ),
                        0.0,
                        dim,
                    );
                }
                if crop.right() < full.right() {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(crop.right(), crop.top()),
                            egui::pos2(full.max.x, crop.bottom()),
                        ),
                        0.0,
                        dim,
                    );
                }
                painter.rect_stroke(
                    crop,
                    0.0,
                    egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    crop.left_top() + egui::vec2(6.0, 6.0),
                    egui::Align2::LEFT_TOP,
                    format!("{} × {}", w.round() as i64, h.round() as i64),
                    egui::FontId::monospace(12.0),
                    egui::Color32::WHITE,
                );
            }

            if self.tool == Tool::Transform {
                if let Some(box_) = self.transform_box {
                    let spec = self.transform_spec.clone();
                    let accent = egui::Color32::from_rgb(90, 190, 255);
                    let quad = GuazzoApp::transform_quad(box_, &spec);
                    let to_screen = |p: [f64; 2]| -> egui::Pos2 {
                        canvas.min + egui::vec2(p[0] as f32 * scale, p[1] as f32 * scale)
                    };
                    let stroke = egui::Stroke::new(1.5_f32, accent);
                    for i in 0..4 {
                        painter.line_segment(
                            [to_screen(quad[i]), to_screen(quad[(i + 1) % 4])],
                            stroke,
                        );
                    }
                    let rotate_offset = 30.0 / scale.max(0.01);
                    let points = GuazzoApp::transform_handle_points(box_, &spec, rotate_offset);
                    for (kind, p) in points {
                        let sp = to_screen(p);
                        match kind {
                            TransformHandle::Move => {}
                            TransformHandle::Reference => {
                                painter.circle_filled(
                                    sp,
                                    4.0,
                                    egui::Color32::from_rgb(255, 90, 90),
                                );
                            }
                            TransformHandle::Rotate => {
                                painter.rect_filled(
                                    egui::Rect::from_center_size(sp, egui::vec2(9.0, 9.0)),
                                    1.0,
                                    egui::Color32::from_rgb(255, 190, 40),
                                );
                                let top = to_screen([
                                    (quad[0][0] + quad[1][0]) * 0.5,
                                    (quad[0][1] + quad[1][1]) * 0.5,
                                ]);
                                painter.line_segment([top, sp], stroke);
                            }
                            _ => {
                                painter.rect_filled(
                                    egui::Rect::from_center_size(sp, egui::vec2(8.0, 8.0)),
                                    1.0,
                                    egui::Color32::WHITE,
                                );
                            }
                        }
                    }
                    if spec.warp.enabled && spec.warp.grid >= 2 {
                        let g = spec.warp.grid.min(5);
                        let warp_point = |gx: usize, gy: usize| -> egui::Pos2 {
                            let fx = gx as f64 / (g - 1) as f64;
                            let fy = gy as f64 / (g - 1) as f64;
                            let base = GuazzoApp::transform_corner(
                                box_,
                                &spec,
                                [
                                    box_[0] as f64 + box_[2] as f64 * fx,
                                    box_[1] as f64 + box_[3] as f64 * fy,
                                ],
                            );
                            let o = spec
                                .warp
                                .offsets
                                .get(gy * g + gx)
                                .copied()
                                .unwrap_or([0.0, 0.0]);
                            to_screen([base[0] + o[0], base[1] + o[1]])
                        };
                        let grid_stroke = egui::Stroke::new(
                            1.0_f32,
                            egui::Color32::from_rgba_premultiplied(90, 190, 255, 170),
                        );
                        for gy in 0..g {
                            for gx in 0..g {
                                if gx + 1 < g {
                                    painter.line_segment(
                                        [warp_point(gx, gy), warp_point(gx + 1, gy)],
                                        grid_stroke,
                                    );
                                }
                                if gy + 1 < g {
                                    painter.line_segment(
                                        [warp_point(gx, gy), warp_point(gx, gy + 1)],
                                        grid_stroke,
                                    );
                                }
                                if gx > 0 && gx + 1 < g && gy > 0 && gy + 1 < g {
                                    painter.circle_filled(warp_point(gx, gy), 3.0, accent);
                                }
                            }
                        }
                    }
                }
            }

            if let Some(selection) = &self.doc.selection {
                let outline = selection.outline();
                let stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0, 160, 255));
                for run in outline.h.iter().take(4000) {
                    let y = run[2] as f32;
                    let p0 = canvas.min + egui::vec2(run[0] as f32 * scale, y * scale);
                    let p1 = canvas.min + egui::vec2(run[1] as f32 * scale, y * scale);
                    painter.line_segment([p0, p1], stroke);
                }
                for run in outline.v.iter().take(4000) {
                    let x = run[2] as f32;
                    let p0 = canvas.min + egui::vec2(x * scale, run[0] as f32 * scale);
                    let p1 = canvas.min + egui::vec2(x * scale, run[1] as f32 * scale);
                    painter.line_segment([p0, p1], stroke);
                }
            }

            for (i, c) in self.samples.iter().enumerate() {
                let p = canvas.min + egui::vec2(i as f32 * 22.0 + 8.0, 8.0);
                painter.rect_filled(
                    egui::Rect::from_min_size(p, egui::vec2(14.0, 14.0)),
                    2.0,
                    egui::Color32::from_rgb(c[0], c[1], c[2]),
                );
                painter.text(
                    p + egui::vec2(18.0, 1.0),
                    egui::Align2::LEFT_TOP,
                    format!("{}", i + 1),
                    egui::FontId::proportional(11.0),
                    egui::Color32::WHITE,
                );
            }
            for (i, (x, y)) in self.count_marks.iter().enumerate() {
                let p = canvas.min + egui::vec2(*x * scale, *y * scale);
                painter.circle_filled(p, 9.0, egui::Color32::from_rgb(230, 40, 40));
                painter.text(
                    p,
                    egui::Align2::CENTER_CENTER,
                    format!("{}", i + 1),
                    egui::FontId::proportional(11.0),
                    egui::Color32::WHITE,
                );
            }
            if let Some(((ax, ay), (bx, by))) = self.ruler {
                let a = canvas.min + egui::vec2(ax * scale, ay * scale);
                let b = canvas.min + egui::vec2(bx * scale, by * scale);
                painter.line_segment(
                    [a, b],
                    egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(80, 170, 255)),
                );
                painter.circle_filled(a, 3.0, egui::Color32::WHITE);
                painter.circle_filled(b, 3.0, egui::Color32::WHITE);
                if let Some(text) = self.ruler_text() {
                    painter.text(
                        a + egui::vec2(6.0, -14.0),
                        egui::Align2::LEFT_BOTTOM,
                        text,
                        egui::FontId::proportional(12.0),
                        egui::Color32::WHITE,
                    );
                }
            }
            for (i, n) in self.notes.iter().enumerate() {
                let p = canvas.min + egui::vec2(n.x * scale, n.y * scale);
                painter.circle_filled(p, 6.0, egui::Color32::from_rgb(255, 210, 70));
                painter.text(
                    p,
                    egui::Align2::CENTER_CENTER,
                    format!("{}", i + 1),
                    egui::FontId::proportional(9.0),
                    egui::Color32::BLACK,
                );
            }

            let to_doc = |pos: egui::Pos2| -> Option<(f32, f32)> {
                if !canvas.contains(pos) {
                    return None;
                }
                Some((
                    (pos.x - canvas.min.x) / scale,
                    (pos.y - canvas.min.y) / scale,
                ))
            };

            let selection_tool = matches!(
                self.tool,
                Tool::RectSelect | Tool::EllipseSelect | Tool::Lasso | Tool::Wand | Tool::Quick
            );
            if response.drag_started() || response.clicked() {
                if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                    if let Some((x, y)) = to_doc(pos) {
                        if self.quick_mask {
                            self.begin_quick_mask_stroke();
                            self.last_paint = None;
                            self.paint_quick_mask(x, y);
                        } else if self.tool == Tool::Crop {
                            self.begin_crop(x, y);
                        } else if self.tool == Tool::MagicErase {
                            self.magic_erase(x, y);
                        } else if self.tool == Tool::Sampler {
                            self.add_sample(x, y);
                        } else if self.tool == Tool::Count {
                            self.count_marks.push((x, y));
                            self.status = format!("Count: {}", self.count_marks.len());
                        } else if self.tool == Tool::Ruler {
                            self.ruler = Some(((x, y), (x, y)));
                            self.status = "Ruler: drag to measure".into();
                        } else if self.tool == Tool::Note {
                            self.open_note_at(x, y, scale);
                        } else if self.tool == Tool::PolyLasso {
                            let close = self.poly_points.len() >= 3
                                && self.poly_points.first().is_some_and(|p| {
                                    let d = ((p[0] as f32 - x).powi(2) + (p[1] as f32 - y).powi(2))
                                        .sqrt();
                                    d <= 8.0 / scale.max(0.01)
                                });
                            if close {
                                let points = self.poly_points.clone();
                                self.commit_polygon_selection(&points);
                            } else {
                                self.poly_points.push([x as f64, y as f64]);
                                self.poly_cursor = Some((x, y));
                                self.status = "Polygon point added — Enter closes".into();
                            }
                        } else if self.tool == Tool::Magnetic {
                            self.magnetic_points = vec![[x as f64, y as f64]];
                            self.status = "Magnetic lasso: drag a rough outline".into();
                        } else if self.tool == Tool::SelectionBrush {
                            // Quick Mask owns the pointer before this branch, so the
                            // Selection Brush is simply inactive while Quick Mask is on.
                            // Alt is captured once and held for the whole stroke.
                            let subtract = ctx.input(|i| i.modifiers.alt);
                            self.begin_selection_brush(x, y, subtract);
                        } else if selection_tool {
                            if self.tool == Tool::Quick {
                                let subtract = ctx.input(|i| i.modifiers.alt);
                                self.quick_select_at(x, y, subtract);
                                self.quick_last = Some((x, y));
                            } else {
                                self.begin_selection(x, y);
                                if self.tool == Tool::Wand {
                                    self.sel_current = Some((x, y));
                                    self.finish_selection();
                                }
                            }
                        } else if self.tool == Tool::Text {
                            match self.text_session.as_ref() {
                                // A live session owns the pointer: corners, the
                                // rotate grip and the body start a drag, and a
                                // press inside the text is left to the overlay.
                                Some(session) => {
                                    let hit = Self::text_session_hit(session, x, y, scale);
                                    if let Some(kind) = hit {
                                        if let Some(session) = self.text_session.as_mut() {
                                            session.drag = Some(kind);
                                        }
                                    }
                                }
                                None => {
                                    if let Some(id) = self.text_layer_at(x, y) {
                                        self.open_text_session(id);
                                        if let Some(session) = self.text_session.as_mut() {
                                            session.drag = Some(TextDragKind::Move);
                                        }
                                    } else {
                                        // Defer: a click makes point text, a
                                        // drag makes a paragraph box.
                                        self.text_press = Some((x, y));
                                    }
                                }
                            }
                        } else if self.tool == Tool::Eyedropper {
                            self.pick_colour(x, y);
                        } else if self.tool == Tool::Clone && ctx.input(|i| i.modifiers.alt) {
                            self.clone_anchor = Some((x, y));
                            self.clone_offset = None;
                            self.status = "Clone source set".into();
                        } else if self.tool == Tool::Gradient {
                            self.last_paint = None;
                            self.begin_change();
                            self.begin_gradient(x, y);
                        } else if self.tool == Tool::Shape {
                            self.last_paint = None;
                            self.begin_change();
                            self.shape_drag = Some((x, y));
                        } else if self.tool == Tool::Pen && self.pen_freeform {
                            self.ff_points.clear();
                            self.ff_points.push([x as f64, y as f64]);
                            self.status = "Freeform: drag a path, release to close".into();
                        } else if self.tool == Tool::Pen {
                            let close = self.pen_anchors.len() >= 3
                                && self.pen_anchors.first().is_some_and(|a| {
                                    let d = ((a.x as f32 - x).powi(2) + (a.y as f32 - y).powi(2))
                                        .sqrt();
                                    d <= 12.0 / scale.max(0.01)
                                });
                            if close {
                                self.commit_pen_path();
                            } else {
                                let a = PathAnchor::new(x as f64, y as f64);
                                self.pen_anchors.push(a);
                                self.pen_drag = Some(self.pen_anchors.len() - 1);
                                self.status = "Pen anchor added — Enter closes".into();
                            }
                        } else if self.tool == Tool::Perspective {
                            let doc = &self.doc;
                            if self.persp_quad.is_none() {
                                let w = doc.width as f32;
                                let h = doc.height as f32;
                                self.persp_quad = Some([
                                    [0.0, 0.0],
                                    [w as f64, 0.0],
                                    [w as f64, h as f64],
                                    [0.0, h as f64],
                                ]);
                            }
                            let threshold = 18.0 / scale.max(0.01);
                            if let Some(quad) = self.persp_quad {
                                let mut best = None;
                                for (i, p) in quad.iter().enumerate() {
                                    let d = ((p[0] as f32 - x).powi(2) + (p[1] as f32 - y).powi(2))
                                        .sqrt();
                                    if d <= threshold && best.is_none_or(|(_, bd)| d < bd) {
                                        best = Some((i, d));
                                    }
                                }
                                self.persp_drag = best.map(|(i, _)| i);
                            }
                        } else if self.tool == Tool::Transform {
                            self.transform_pointer_down(x, y, scale);
                        } else if self.tool == Tool::Move {
                            let can = !self.mask_edit
                                && self
                                    .doc
                                    .find(self.active)
                                    .is_some_and(|l| l.kind == LayerKind::Pixel && !l.locked);
                            if can {
                                self.begin_change();
                                self.move_start = Some((x, y));
                                self.move_changed = false;
                                self.move_snapshot =
                                    self.doc.find(self.active).map(|l| snapshot_grid(&l.grid));
                                self.status = "Move: drag pixels".into();
                            } else {
                                self.status = "Move needs an unlocked pixel layer".into();
                            }
                        } else if self.tool == Tool::ColourReplace {
                            if self.replace_target.is_none() {
                                self.pick_replace_target(x, y);
                            }
                            self.last_paint = None;
                            self.begin_change();
                        } else if self.tool == Tool::BgErase {
                            if self.bg_target.is_none() {
                                self.pick_bg_target(x, y);
                            }
                            self.last_paint = None;
                            self.begin_change();
                        } else if self.tool == Tool::Patch {
                            if self.doc.selection.is_none() {
                                self.status = "Patch needs a selection".into();
                            } else if self
                                .doc
                                .find(self.active)
                                .is_some_and(|l| l.kind == LayerKind::Pixel && !l.locked)
                            {
                                self.begin_change();
                                self.patch_start = Some((x, y));
                                self.last_paint = None;
                                self.status = "Patch: drag to the source area".into();
                            }
                        } else {
                            self.last_paint = None;
                            self.begin_change();
                        }
                    }
                }
            }

            let mut sample = None;
            let mut paint_samples: Vec<(f32, f32)> = Vec::new();
            if response.clicked() || response.dragged() {
                ctx.input(|i| {
                    for event in &i.events {
                        if let egui::Event::PointerMoved(pos) = event {
                            if let Some(p) = to_doc(*pos) {
                                if paint_samples.last().copied() != Some(p) {
                                    paint_samples.push(p);
                                }
                            }
                        }
                    }
                });
                if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                    if let Some(p) = to_doc(pos) {
                        if paint_samples.last().copied() != Some(p) {
                            paint_samples.push(p);
                        }
                    }
                }
                sample = paint_samples.last().copied();
            }

            if let Some((x, y)) = sample {
                if self.quick_mask {
                    if let Some(last) = self.last_paint {
                        self.paint_quick_mask_segment(last, (x, y));
                    } else {
                        self.paint_quick_mask(x, y);
                    }
                    self.last_paint = Some((x, y));
                } else if self.tool == Tool::Crop {
                    self.drag_crop(x, y);
                } else if self.tool == Tool::Ruler {
                    if let Some((a, _)) = self.ruler {
                        self.ruler = Some((a, (x, y)));
                    }
                } else if self.tool == Tool::PolyLasso {
                    self.poly_cursor = Some((x, y));
                } else if self.tool == Tool::Magnetic {
                    let push = self.magnetic_points.last().is_none_or(|last| {
                        (last[0] - x as f64).abs() + (last[1] - y as f64).abs() >= 2.0
                    });
                    if push && self.magnetic_points.len() < 512 {
                        self.magnetic_points.push([x as f64, y as f64]);
                    }
                } else if selection_tool {
                    if self.tool == Tool::Quick {
                        let moved = self
                            .quick_last
                            .is_none_or(|(lx, ly)| (lx - x).abs() > 3.0 || (ly - y).abs() > 3.0);
                        if moved {
                            let subtract = ctx.input(|i| i.modifiers.alt);
                            self.quick_select_at(x, y, subtract);
                            self.quick_last = Some((x, y));
                        }
                    } else if self.tool != Tool::Wand {
                        self.drag_selection(x, y);
                    }
                } else if self.tool == Tool::Fill {
                    if response.clicked() {
                        self.fill(x as i64, y as i64);
                    }
                } else if self.tool == Tool::Gradient {
                    self.gradient_to = Some((x, y));
                } else if self.tool == Tool::Shape {
                    let end = if ctx.input(|i| i.modifiers.shift) {
                        self.shape_drag
                            .map(|(ax, ay)| {
                                constrained_shape_end(self.shape_kind, (ax, ay), (x, y))
                            })
                            .unwrap_or((x, y))
                    } else {
                        (x, y)
                    };
                    self.shape_to = Some(end);
                } else if self.tool == Tool::Pen {
                    if self.pen_freeform {
                        if let Some(last) = self.ff_points.last() {
                            if (last[0] - x as f64).abs() + (last[1] - y as f64).abs() >= 2.0 {
                                self.ff_points.push([x as f64, y as f64]);
                            }
                        }
                    } else if let Some(i) = self.pen_drag {
                        if let Some(anchor) = self.pen_anchors.get(i).copied() {
                            let dx = x as f64 - anchor.x;
                            let dy = y as f64 - anchor.y;
                            self.pen_anchors[i] = pen_handle_for(&anchor, dx, dy);
                        }
                    }
                } else if self.tool == Tool::Perspective {
                    if let (Some(i), Some(quad)) = (self.persp_drag, self.persp_quad.as_mut()) {
                        quad[i] = [
                            x.clamp(0.0, self.doc.width as f32) as f64,
                            y.clamp(0.0, self.doc.height as f32) as f64,
                        ];
                    }
                } else if self.tool == Tool::Transform {
                    self.transform_pointer_move(x, y);
                } else if self.tool == Tool::Move {
                    if let Some((sx, sy)) = self.move_start {
                        let dx = (x - sx).round() as i64;
                        let dy = (y - sy).round() as i64;
                        if dx != 0 || dy != 0 {
                            self.move_changed = true;
                        }
                        self.move_pixels(dx, dy);
                    }
                } else if self.tool == Tool::Patch {
                    // The offset is applied on release.
                } else if self.tool == Tool::Text {
                    // Text handles are moved once per frame where the overlay
                    // is drawn, so the pointer never paints on the canvas while
                    // a text session is live.
                } else if self.tool == Tool::SelectionBrush {
                    if self.selection_brush_buffer.is_some() {
                        self.paint_selection_brush_dab(x, y);
                    }
                } else if response.clicked() || response.dragged() {
                    if self.brush_airbrush && matches!(self.tool, Tool::Brush | Tool::Eraser) {
                        self.airbrush_pos = Some((x, y));
                    }
                    for (x, y) in paint_samples {
                        let (px, py) = if self.brush_smooth > 0.0 {
                            let chase = (1.0 - self.brush_smooth / 100.0).max(0.02) as f64;
                            let from = self.brush_smooth_pos.unwrap_or((x, y));
                            let nx = from.0 as f64 + (x as f64 - from.0 as f64) * chase;
                            let ny = from.1 as f64 + (y as f64 - from.1 as f64) * chase;
                            let p = (nx as f32, ny as f32);
                            self.brush_smooth_pos = Some(p);
                            self.brush_smooth_target = Some((x, y));
                            p
                        } else {
                            self.brush_smooth_pos = None;
                            self.brush_smooth_target = None;
                            (x, y)
                        };
                        match self.last_paint {
                            Some(last) => self.paint_segment(last, (px, py)),
                            None => {
                                self.paint_prev = None;
                                self.paint(px, py, None);
                            }
                        }
                        self.last_paint = Some((px, py));
                    }
                }
            }

            if response.drag_stopped() || response.clicked() {
                if self.brush_smooth > 0.0 {
                    if let (Some(tip), Some(target)) =
                        (self.brush_smooth_pos, self.brush_smooth_target)
                    {
                        if (tip.0 - target.0).abs() > 0.5 || (tip.1 - target.1).abs() > 0.5 {
                            self.paint_segment(tip, target);
                        }
                    }
                    self.brush_smooth_pos = None;
                    self.brush_smooth_target = None;
                }
                self.airbrush_pos = None;
                self.airbrush_tick = None;
                self.last_paint = None;
                if self.quick_mask {
                    self.finish_quick_mask_stroke();
                }
                if self.tool == Tool::Magnetic {
                    self.finish_magnetic_lasso();
                }
                if self.tool == Tool::Ruler {
                    if let Some((ax, ay)) = sample {
                        let a = self.ruler.map(|(a, _)| a).unwrap_or((ax, ay));
                        self.ruler = Some((a, (ax, ay)));
                        if let Some(text) = self.ruler_text() {
                            self.status = format!("Ruler {text}");
                        }
                    }
                }
                if self.tool == Tool::Crop {
                    if let Some((x, y)) = sample {
                        self.finish_crop(x, y);
                    }
                } else if self.tool == Tool::SelectionBrush {
                    self.finish_selection_brush();
                } else if selection_tool {
                    if self.tool != Tool::Wand {
                        self.finish_selection();
                    }
                } else if self.tool == Tool::Gradient {
                    if let Some((x, y)) = sample.or(self.gradient_to) {
                        self.apply_gradient(x, y);
                        self.commit_change("Gradient");
                    }
                } else if self.tool == Tool::Pen {
                    self.pen_drag = None;
                    if self.pen_freeform {
                        self.commit_freeform_path();
                    }
                } else if self.tool == Tool::Perspective {
                    self.persp_drag = None;
                } else if self.tool == Tool::Transform {
                    self.transform_pointer_up();
                } else if self.tool == Tool::Shape {
                    let drag = self.shape_drag.take();
                    let raw_to = sample.or(self.shape_to);
                    self.shape_to = None;
                    if let (Some((ax, ay)), Some(raw_to)) = (drag, raw_to) {
                        let to = if ctx.input(|i| i.modifiers.shift) {
                            constrained_shape_end(self.shape_kind, (ax, ay), raw_to)
                        } else {
                            raw_to
                        };
                        self.apply_shape(ax, ay, to.0, to.1);
                        self.commit_change("Shape");
                    }
                } else if self.tool == Tool::Move {
                    self.move_start = None;
                    self.move_snapshot = None;
                    if self.move_changed {
                        self.commit_change("Move");
                    } else {
                        self.stroke_before = None;
                    }
                    self.move_changed = false;
                } else if self.tool == Tool::Patch {
                    if let Some((sx, sy)) = self.patch_start.take() {
                        if let Some((x, y)) = sample {
                            let dx = (sx - x).round() as i64;
                            let dy = (sy - y).round() as i64;
                            if self.apply_patch(dx, dy) {
                                self.commit_change("Patch");
                            } else {
                                self.stroke_before = None;
                                self.status = "Patch found nothing to copy".into();
                            }
                        } else {
                            self.stroke_before = None;
                        }
                    }
                } else if self.tool == Tool::Text {
                    // A click makes point text and a drag makes a paragraph
                    // box; a release outside a live box commits it. The release
                    // may sit past the canvas edge, so it is not clipped here.
                    let pointer = ctx.input(|i| i.pointer.interact_pos()).map(|pos| {
                        (
                            (pos.x - canvas.min.x) / scale,
                            (pos.y - canvas.min.y) / scale,
                        )
                    });
                    if let Some(start) = self.text_press.take() {
                        self.finish_text_press(start, pointer, scale);
                    } else {
                        let commit = if let Some(session) = self.text_session.as_mut() {
                            let handle_drag = session.drag.take();
                            let overlay = session.overlay_rect;
                            let outside = ctx
                                .input(|i| i.pointer.interact_pos())
                                .is_some_and(|pos| overlay.is_none_or(|rect| !rect.contains(pos)));
                            Self::text_release_should_commit(handle_drag, outside)
                        } else {
                            false
                        };
                        if commit {
                            self.commit_text_session();
                        }
                    }
                } else if self.tool != Tool::Text {
                    let label = if self.tool == Tool::Fill {
                        "Fill"
                    } else if self.tool == Tool::Eyedropper {
                        ""
                    } else {
                        self.tool_label()
                    };
                    if !label.is_empty() {
                        self.commit_change(label);
                    }
                }
            }
        });

        self.show_tab_overview(ctx);
        // Record the keyboard owner for the next frame, before egui's
        // begin_pass can clear it on Escape.
        self.last_focused_id = ctx.memory(|m| m.focused());
    }
}

fn scattered_dabs(settings: &BrushSettings, base: &DabBase, seed: u32) -> Vec<DabVariant> {
    let mut rnd = brush_random(seed);
    dab_variation(settings, base, &mut rnd)
}

fn constrained_shape_end(kind: ShapeKind, start: (f32, f32), end: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    match kind {
        ShapeKind::Line => {
            let len = dx.abs().max(dy.abs());
            let sx = if dx < 0.0 { -1.0 } else { 1.0 };
            let sy = if dy < 0.0 { -1.0 } else { 1.0 };
            if dx.abs() >= dy.abs() * 2.0 {
                (start.0 + sx * len, start.1)
            } else if dy.abs() >= dx.abs() * 2.0 {
                (start.0, start.1 + sy * len)
            } else {
                (start.0 + sx * len, start.1 + sy * len)
            }
        }
        ShapeKind::Rectangle | ShapeKind::Rounded | ShapeKind::Ellipse => {
            let len = dx.abs().max(dy.abs());
            let sx = if dx < 0.0 { -1.0 } else { 1.0 };
            let sy = if dy < 0.0 { -1.0 } else { 1.0 };
            (start.0 + sx * len, start.1 + sy * len)
        }
        _ => end,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenKind {
    Project,
    Psd,
    Image,
}

fn open_kind(path: &std::path::Path) -> Option<OpenKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "json" | "guazzo" => Some(OpenKind::Project),
        "psd" | "psb" => Some(OpenKind::Psd),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" => Some(OpenKind::Image),
        _ => None,
    }
}

fn autosave_path() -> PathBuf {
    autosave_path_from(
        std::env::var_os("GUAZZO_AUTOSAVE_DIR").map(PathBuf::from),
        platform_data_dir(),
    )
}

/// Pure path assembly so the override and platform base can be tested
/// without mutating process environment.
fn autosave_path_from(override_dir: Option<PathBuf>, base: PathBuf) -> PathBuf {
    override_dir
        .map(|dir| dir.join("autosave-v2.bin"))
        .unwrap_or_else(|| base.join("autosave-v2.bin"))
}

#[cfg(target_os = "windows")]
fn platform_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Guazzo")
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Library")
        .join("Application Support")
        .join("Guazzo")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        if dir.is_absolute() {
            return dir.join("guazzo");
        }
    }
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".local").join("share").join("guazzo")
}

#[cfg(not(any(target_os = "windows", unix)))]
fn platform_data_dir() -> PathBuf {
    std::env::temp_dir().join("guazzo")
}

fn filter_menu(ui: &mut egui::Ui, dialog: &mut Option<FilterDialog>) {
    let mut group = "";
    for (index, spec) in FILTER_SPECS.iter().enumerate() {
        if spec.group != group {
            group = spec.group;
            if index > 0 {
                ui.separator();
            }
            ui.label(egui::RichText::new(group).small().weak());
        }
        if ui.button(spec.label).clicked() {
            *dialog = Some(FilterDialog {
                spec: index,
                amount: spec.default,
            });
            ui.close();
        }
    }
}

fn run_filter_op(
    grid: &mut guazzo_core::tile::TileGrid,
    rect: F2Rect,
    op: FilterOp,
    amount: f64,
    mask: Option<&dyn guazzo_core::mask::PixelMask>,
) {
    match op {
        FilterOp::Gaussian => apply_filter(
            grid,
            rect.x as i64,
            rect.y as i64,
            rect.w as i64,
            rect.h as i64,
            FilterOptions {
                kind: FilterKind::Blur,
                amount,
            },
            mask,
        ),
        FilterOp::Motion => filters2::motion_blur(grid, rect, 0.0, amount, mask),
        FilterOp::RadialZoom => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::radial_blur(g, rect, amount, RadialMode::Zoom, None, None)
        }),
        FilterOp::RadialSpin => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::radial_blur(g, rect, amount, RadialMode::Spin, None, None)
        }),
        FilterOp::Box => filters2::box_blur(grid, rect, amount, 2, mask),
        FilterOp::Sharpen => apply_filter(
            grid,
            rect.x as i64,
            rect.y as i64,
            rect.w as i64,
            rect.h as i64,
            FilterOptions {
                kind: FilterKind::Sharpen,
                amount,
            },
            mask,
        ),
        FilterOp::Unsharp => apply_filter(
            grid,
            rect.x as i64,
            rect.y as i64,
            rect.w as i64,
            rect.h as i64,
            FilterOptions {
                kind: FilterKind::Unsharp,
                amount,
            },
            mask,
        ),
        FilterOp::Noise => apply_filter(
            grid,
            rect.x as i64,
            rect.y as i64,
            rect.w as i64,
            rect.h as i64,
            FilterOptions {
                kind: FilterKind::Noise,
                amount,
            },
            mask,
        ),
        FilterOp::Median => filters2::median_filter(grid, rect, amount, mask),
        FilterOp::Dust => filters2::dust_scratches(grid, rect, amount, mask),
        FilterOp::Pinch => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::spherize(g, rect, amount, SpherizeMode::Pinch)
        }),
        FilterOp::Spherize => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::spherize(g, rect, amount, SpherizeMode::Spherize)
        }),
        FilterOp::Twirl => {
            filters2::with_selection_mask(grid, rect, mask, |g| filters2::twirl(g, rect, amount))
        }
        FilterOp::Ripple => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::ripple(g, rect, amount, 30.0, 0.0)
        }),
        FilterOp::Wave => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::wave(g, rect, amount, 60.0, 0.0)
        }),
        FilterOp::Polar => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::polar_coordinates(
                g,
                rect,
                if amount < 0.5 {
                    PolarMode::RectToPolar
                } else {
                    PolarMode::PolarToRect
                },
            )
        }),
        FilterOp::FindEdges => filters2::find_edges(grid, rect, mask),
        FilterOp::Emboss => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::emboss(g, rect, amount, 3.0, 100.0)
        }),
        FilterOp::Solarize => {
            filters2::with_selection_mask(grid, rect, mask, |g| filters2::solarize(g, rect, amount))
        }
        FilterOp::Trace => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::trace_contour(g, rect, amount)
        }),
        FilterOp::Oil => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::oil_paint(g, rect, amount, 12)
        }),
        FilterOp::Clouds => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::clouds(
                g,
                rect,
                amount.round().clamp(1.0, 40.0) as u32,
                1.0,
                CloudMode::Clouds,
            )
        }),
        FilterOp::DifferenceClouds => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::clouds(
                g,
                rect,
                amount.round().clamp(1.0, 40.0) as u32,
                1.0,
                CloudMode::Difference,
            )
        }),
        FilterOp::LensFlare => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::lens_flare(
                g,
                rect,
                rect.x + rect.w / 2.0,
                rect.y + rect.h / 2.0,
                amount,
            )
        }),
        FilterOp::Mosaic => apply_filter(
            grid,
            rect.x as i64,
            rect.y as i64,
            rect.w as i64,
            rect.h as i64,
            FilterOptions {
                kind: FilterKind::Pixelate,
                amount,
            },
            mask,
        ),
        FilterOp::Crystallize => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::crystallize(g, rect, amount)
        }),
        FilterOp::HighPass => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::high_pass(g, rect, amount)
        }),
        FilterOp::Offset => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::offset_filter(g, rect, amount, (amount / 2.0).round())
        }),
        FilterOp::Minimum => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::min_max(g, rect, amount, MinMaxMode::Minimum)
        }),
        FilterOp::Maximum => filters2::with_selection_mask(grid, rect, mask, |g| {
            filters2::min_max(g, rect, amount, MinMaxMode::Maximum)
        }),
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([800.0, 560.0])
            .with_title("Guazzo"),
        ..Default::default()
    };
    eframe::run_native(
        "Guazzo",
        options,
        Box::new(|cc| Ok(Box::new(GuazzoApp::new(cc)))),
    )
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    fn grid_pixels(grid: &guazzo_core::tile::TileGrid) -> Vec<u8> {
        let w = grid.width() as i64;
        let h = grid.height() as i64;
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        let _ = grid.read_rect(0, 0, w, h, &mut out);
        out
    }

    #[test]
    fn histogram_samples_rgb_luma_and_clipping() {
        // The helper samples every fourth pixel, so place one interesting
        // pixel in each sampled slot of a 16-pixel composite.
        let mut rgba = vec![128u8; 16 * 4];
        for (i, c) in [
            [0u8, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 0, 0, 255],
            [128, 128, 128, 255],
        ]
        .iter()
        .enumerate()
        {
            let o = i * 4 * 4;
            rgba[o..o + 4].copy_from_slice(c);
        }
        let s = sample_histogram(&rgba);
        assert_eq!(s.luma.iter().sum::<u32>(), 4);
        assert_eq!(s.luma[0], 1);
        assert_eq!(s.luma[6], 1); // red: 255*54/256 / 8
        assert_eq!(s.luma[16], 1); // mid grey
        assert_eq!(s.luma[31], 1);
        assert_eq!(s.red[31], 2); // white + red
        assert_eq!(s.green[31], 1);
        assert_eq!(s.blue[0], 2); // black + red
        assert_eq!(s.clipped_black, 1);
        assert_eq!(s.clipped_white, 1);
    }

    #[test]
    fn info_pointer_state_tracks_hover_and_clears_on_leave() {
        let mut app = GuazzoApp::blank_app();
        app.zoom = 1.0;
        app.pan = egui::Vec2::ZERO;
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1000.0));
        let map = |pos| {
            pointer_to_doc(
                pos,
                bounds,
                app.zoom,
                app.pan,
                app.doc.width,
                app.doc.height,
            )
        };
        app.info_pointer = map(Some(bounds.center()));
        let (x, y) = app.info_pointer.expect("centre of canvas is hoverable");
        assert!((x - app.doc.width as f32 / 2.0).abs() < 2.0);
        assert!((y - app.doc.height as f32 / 2.0).abs() < 2.0);
        app.info_pointer = map(None);
        assert_eq!(app.info_pointer, None);
        app.info_pointer = map(Some(egui::pos2(-50.0, -50.0)));
        assert_eq!(app.info_pointer, None);
    }

    #[test]
    fn new_fill_layer_adds_editable_recipe_with_one_undo_entry() {
        let mut app = GuazzoApp::blank_app();
        let before = app.history.position();
        let layers_before = app.doc.all_layers().len();
        app.fill_dialog = FillLayerDialog::blank([10, 20, 30], default_fill_pattern());
        app.fill_dialog.kind = FillLayerKind::Solid;
        app.fill_dialog.color = [10, 20, 30];
        app.add_fill_layer();
        assert_eq!(app.doc.all_layers().len(), layers_before + 1);
        assert_eq!(app.history.position(), before + 1);
        let id = app.active;
        let layer = app.doc.find(id).expect("active fill layer");
        assert_eq!(layer.kind, LayerKind::Fill);
        let fill = layer.fill.as_ref().expect("editable fill recipe");
        assert_eq!(fill.color, [10, 20, 30]);
        assert!(fill.gradient.is_none());
        assert!(fill.pattern.is_none());
        assert!(!app.fill_dialog.open);
        app.undo();
        assert_eq!(app.doc.all_layers().len(), layers_before);
    }

    #[test]
    fn fill_layer_recipes_round_trip_gradient_and_pattern() {
        let mut dialog = FillLayerDialog::blank([1, 2, 3], default_fill_pattern());
        dialog.kind = FillLayerKind::Gradient;
        let (_, gradient, pattern, name) = dialog.recipe();
        assert_eq!(name, "Gradient Fill");
        assert!(pattern.is_none());
        let gradient = gradient.expect("gradient json");
        assert_eq!(gradient["type"], "linear");
        assert_eq!(gradient["stops"].as_array().unwrap().len(), 2);

        dialog.kind = FillLayerKind::Pattern;
        let (_, gradient_for_pattern, pattern, name) = dialog.recipe();
        assert_eq!(name, "Pattern Fill");
        assert!(gradient_for_pattern.is_none());
        let pattern = pattern.expect("pattern json");
        assert_eq!(pattern["kind"], "checker");

        let mut app = GuazzoApp::blank_app();
        let grad_id = app
            .doc
            .add_fill_layer([0, 0, 0], "Gradient Fill", Some(gradient), None);
        let gfill = app.doc.find(grad_id).unwrap().fill.as_ref().unwrap();
        assert_eq!(gfill.gradient.as_ref().unwrap().stops.len(), 2);
        assert!(gfill.pattern.is_none());
        let pat_id = app
            .doc
            .add_fill_layer([0, 0, 0], "Pattern Fill", None, Some(pattern));
        let pfill = app.doc.find(pat_id).unwrap().fill.as_ref().unwrap();
        assert!(pfill.pattern.is_some());
        assert!(pfill.gradient.is_none());
    }

    #[test]
    fn bake_filters_is_one_undo_entry_and_clears_the_stack() {
        let mut app = GuazzoApp::blank_app();
        let id = app.active;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(2, 2, 8, 8, [30, 60, 200, 255]);
        app.doc.find_mut(id).unwrap().filter_stack = vec![
            guazzo_core::document::FilterRecipe {
                id: "solarize".into(),
                amount: 128.0,
                enabled: true,
            },
            guazzo_core::document::FilterRecipe {
                id: "mosaic".into(),
                amount: 4.0,
                enabled: true,
            },
        ];
        let before = app.history.position();
        let preview = app.doc.composite().unwrap();
        app.bake_filters();
        assert_eq!(app.history.position(), before + 1);
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Bake Filters")
        );
        assert!(app.doc.find(id).unwrap().filter_stack.is_empty());
        assert_eq!(app.doc.composite().unwrap(), preview);
        app.undo();
        assert_eq!(app.history.position(), before);
        assert_eq!(app.doc.find(id).unwrap().filter_stack.len(), 2);
    }

    #[test]
    fn clone_stamp_copies_pixels_and_dodge_brightens() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Paint");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(10, 10, 1, 1, &[180, 40, 40, 255])
            .unwrap();
        app.tool = Tool::Clone;
        app.brush_size = 3.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.clone_anchor = Some((10.0, 10.0));
        app.paint(30.0, 30.0, None);
        let cloned = app.doc.find(layer).unwrap().grid.pixel(30, 30).unwrap();
        assert!(cloned[0] > cloned[1], "clone should carry the red source");

        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(40, 40, 1, 1, &[90, 90, 90, 255])
            .unwrap();
        app.tool = Tool::Dodge;
        app.retouch_amount = 100.0;
        app.paint(40.0, 40.0, None);
        let dodged = app.doc.find(layer).unwrap().grid.pixel(40, 40).unwrap();
        assert!(
            dodged[0] > 90 && dodged[1] > 90 && dodged[2] > 90,
            "dodge should lighten the pixel, got {dodged:?}"
        );
    }

    #[test]
    fn move_shifts_pixels_and_clears_the_old_spot() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Move");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(10, 10, 1, 1, &[12, 34, 56, 255])
            .unwrap();
        app.move_snapshot = Some(snapshot_grid(&app.doc.find(layer).unwrap().grid));
        app.move_pixels(20, 5);
        let grid = &app.doc.find(layer).unwrap().grid;
        assert_eq!(grid.pixel(30, 15), Some([12, 34, 56, 255]));
        assert_eq!(grid.pixel(10, 10), Some([0, 0, 0, 0]));
    }

    #[test]
    fn pattern_stamp_paints_two_pattern_cells() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Pattern");
        app.active = layer;
        app.tool = Tool::PatternStamp;
        app.brush_size = 32.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;
        app.pattern.size = 8;
        app.paint(8.0, 8.0, None);
        let grid = &app.doc.find(layer).unwrap().grid;
        let a = grid.pixel(2, 2).expect("pattern cell a");
        let b = grid.pixel(10, 2).expect("pattern cell b");
        assert_ne!(a[..3], b[..3], "checker cells should differ: {a:?} {b:?}");
        assert!(a[3] > 200 && b[3] > 200, "pattern should be opaque");
    }

    #[test]
    fn colour_replace_turns_the_target_towards_the_new_colour() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Replace");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(20, 20, 1, 1, &[200, 20, 20, 255])
            .unwrap();
        app.tool = Tool::ColourReplace;
        app.brush_size = 12.0;
        app.brush_hardness = 100.0;
        app.color = [20, 20, 200];
        app.replace_tolerance = 0.0;
        app.pick_replace_target(20.0, 20.0);
        app.paint(20.0, 20.0, None);
        let px = app.doc.find(layer).unwrap().grid.pixel(20, 20).unwrap();
        assert!(px[2] > px[0], "replacement should be blue-dominant: {px:?}");
    }

    #[test]
    fn background_eraser_removes_the_target_colour() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Erase");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(20, 20, 1, 1, &[200, 20, 20, 255])
            .unwrap();
        app.tool = Tool::BgErase;
        app.brush_size = 6.0;
        app.brush_hardness = 100.0;
        app.bg_target = Some([200, 20, 20]);
        app.bg_tolerance = 0.0;
        app.paint(20.0, 20.0, None);
        let px = app.doc.find(layer).unwrap().grid.pixel(20, 20).unwrap();
        assert_eq!(px[3], 0, "target pixel should be erased: {px:?}");
    }

    #[test]
    fn patch_copies_from_the_dragged_source_area() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Patch");
        app.active = layer;
        {
            let grid = &mut app.doc.find_mut(layer).unwrap().grid;
            grid.write_rect(12, 12, 1, 1, &[200, 20, 20, 255]).unwrap();
            grid.write_rect(22, 12, 1, 1, &[20, 20, 200, 255]).unwrap();
        }
        let mut selection = SelectionMask::new(64, 64);
        selection.select_rect(10.0, 10.0, 5.0, 5.0);
        app.doc.selection = Some(selection);
        app.apply_patch(10, 0);
        let px = app.doc.find(layer).unwrap().grid.pixel(12, 12).unwrap();
        assert!(px[2] > px[0], "patch should copy the blue source: {px:?}");
    }

    #[test]
    fn magic_eraser_clears_the_clicked_region() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Erase");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .fill_rect(10, 10, 5, 5, [200, 20, 20, 255]);
        app.tool = Tool::MagicErase;
        app.quick_tolerance = 0.0;
        app.magic_erase(12.0, 12.0);
        let px = app.doc.find(layer).unwrap().grid.pixel(12, 12).unwrap();
        assert_eq!(px[3], 0, "magic eraser should clear the region: {px:?}");
        let px = app.doc.find(layer).unwrap().grid.pixel(100, 100).unwrap();
        assert_eq!(px[3], 0);
    }

    #[test]
    fn quick_selection_adds_then_subtracts_the_same_region() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Quick");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .fill_rect(10, 10, 6, 6, [20, 200, 20, 255]);
        app.tool = Tool::Quick;
        app.quick_tolerance = 0.0;
        app.quick_select_at(12.0, 12.0, false);
        assert!(
            app.doc
                .selection
                .as_ref()
                .is_some_and(|m| m.alpha_at(12, 12) > 0),
            "quick selection should add the region"
        );
        app.quick_select_at(12.0, 12.0, true);
        assert!(
            app.doc.selection.is_none(),
            "subtracting the same region clears it"
        );
    }

    #[test]
    fn polygonal_lasso_closes_into_a_selection() {
        let mut app = GuazzoApp::blank_app();
        app.tool = Tool::PolyLasso;
        app.commit_polygon_selection(&[[2.0, 2.0], [30.0, 2.0], [30.0, 30.0]]);
        assert!(
            app.doc
                .selection
                .as_ref()
                .is_some_and(|m| m.alpha_at(10, 10) > 0),
            "polygon interior should be selected"
        );
    }

    #[test]
    fn magnetic_lasso_snaps_and_selects() {
        let mut app = GuazzoApp::blank_app();
        app.tool = Tool::Magnetic;
        app.magnetic_points = vec![[4.0, 4.0], [30.0, 4.0], [30.0, 30.0]];
        app.finish_magnetic_lasso();
        assert!(
            app.doc
                .selection
                .as_ref()
                .is_some_and(|m| m.alpha_at(15, 15) > 0),
            "magnetic lasso should select its polygon"
        );
    }

    #[test]
    fn pencil_paints_a_hard_disc() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Pencil");
        app.active = layer;
        app.tool = Tool::Pencil;
        app.brush_size = 8.0;
        app.color = [10, 20, 30];
        app.begin_change();
        app.paint(50.0, 50.0, None);
        app.commit_change("Pencil");
        let grid = &app.doc.find(layer).unwrap().grid;
        assert_eq!(grid.pixel(50, 50).unwrap(), [10, 20, 30, 255]);
        assert_eq!(grid.pixel(56, 50).unwrap()[3], 255);
        assert_eq!(grid.pixel(60, 50).unwrap()[3], 0);
    }

    #[test]
    fn mixer_brush_blends_the_underlying_colour() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Mix");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .fill_rect(40, 40, 20, 20, [200, 0, 0, 255]);
        app.tool = Tool::Mixer;
        app.brush_size = 6.0;
        app.mixer_wet = 50.0;
        app.color = [0, 0, 200];
        app.begin_change();
        app.paint(50.0, 50.0, None);
        app.commit_change("Mixer");
        let px = app.doc.find(layer).unwrap().grid.pixel(50, 50).unwrap();
        assert!(
            px[0] > 0 && px[2] > 0,
            "mixer should blend both colours: {px:?}"
        );
    }

    #[test]
    fn pen_path_closes_into_a_selection() {
        let mut app = GuazzoApp::blank_app();
        app.pen_anchors = vec![
            PathAnchor::new(10.0, 10.0),
            PathAnchor::new(30.0, 10.0),
            PathAnchor::new(20.0, 30.0),
        ];
        app.commit_pen_path();
        assert!(app.pen_anchors.is_empty());
        let sel = app.doc.selection.as_ref().expect("pen selection");
        assert!(sel.alpha_at(20, 15) > 0);
        assert_eq!(sel.alpha_at(2, 2), 0);
    }

    #[test]
    fn effects_dialog_applies_and_undo_clears() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Styled");
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .write_rect(10, 10, 1, 1, &[200, 40, 40, 255])
            .unwrap();
        app.active = id;
        app.fx_shadow = true;
        app.fx_stroke = true;
        app.fx_glow = true;
        app.fx_fill = true;
        app.fx_grad = true;
        app.fx_inner_shadow = true;
        app.fx_inner_glow = true;
        app.fx_bevel = true;
        app.apply_effects();
        assert!(app
            .doc
            .find(id)
            .unwrap()
            .effects
            .as_ref()
            .is_some_and(|fx| fx.drop_shadow.len() == 1
                && fx.stroke.len() == 1
                && fx.outer_glow.is_some()
                && fx.solid_fill.len() == 1
                && fx.gradient_overlay.len() == 1
                && fx.gradient_overlay[0].color_stops.len() == 2
                && fx.inner_shadow.len() == 1
                && fx.inner_glow.is_some()
                && fx.bevel.as_ref().is_some_and(|b| {
                    b.direction.as_deref() == Some("up")
                        && b.enabled == Some(true)
                        && b.size == Some(5.0)
                })));
        assert!(app.history.undo(&mut app.doc));
        assert!(app.doc.find(id).unwrap().effects.is_none());
    }

    #[test]
    fn adjustment_layer_darkens_and_undo_restores() {
        let mut app = GuazzoApp::blank_app();
        app.add_adjustment_layer("brightness-contrast");
        assert_eq!(app.doc.find(app.active).unwrap().kind, LayerKind::Adjust);
        app.adjust.kind = AdjustKind::BrightnessContrast;
        app.adjust.brightness = -50.0;
        app.apply_adjustment();
        let dark = app.doc.composite().unwrap();
        assert!(dark[0] < 200, "expected darkened backdrop, got {}", dark[0]);
        assert!(app.history.undo(&mut app.doc));
        let restored = app.doc.composite().unwrap();
        assert_eq!(restored[0], 255);
    }

    #[test]
    fn perspective_identity_crop_keeps_pixels() {
        let mut app = GuazzoApp::blank_app();
        let mut doc = Document::new(32, 32).unwrap();
        doc.add_background("Background");
        let id = doc.add_layer("Pixels");
        doc.find_mut(id)
            .unwrap()
            .grid
            .write_rect(10, 10, 1, 1, &[200, 30, 40, 255])
            .unwrap();
        app.doc = doc;
        app.active = id;
        app.apply_perspective_quad([[0.0, 0.0], [32.0, 0.0], [32.0, 32.0], [0.0, 32.0]]);
        assert_eq!((app.doc.width, app.doc.height), (32, 32));
        let px = app.doc.composite().unwrap();
        let o = ((10 * 32 + 10) * 4) as usize;
        assert_eq!(&px[o..o + 4], &[200, 30, 40, 255]);
    }

    #[test]
    fn shift_constrains_shapes_to_a_square_and_45_degree_line() {
        let square = constrained_shape_end(ShapeKind::Rectangle, (10.0, 20.0), (50.0, 30.0));
        assert_eq!(square, (50.0, 60.0));
        let line = constrained_shape_end(ShapeKind::Line, (0.0, 0.0), (30.0, -12.0));
        assert_eq!(line, (30.0, 0.0));
    }

    #[test]
    fn shape_tool_fills_a_rectangle() {
        let mut app = GuazzoApp::blank_app();
        app.color = [220, 20, 20];
        app.shape_kind = ShapeKind::Rectangle;
        app.apply_shape(2.0, 2.0, 12.0, 12.0);
        let pixels = app.doc.composite().unwrap();
        let at = |x: i64, y: i64| {
            let o = ((y * app.doc.width + x) * 4) as usize;
            [pixels[o], pixels[o + 1], pixels[o + 2]]
        };
        assert_eq!(at(5, 5), [220, 20, 20]);
        assert_eq!(at(500, 500), [255, 255, 255]);
    }

    #[test]
    fn gradient_paints_from_and_to_colours() {
        let mut app = GuazzoApp::blank_app();
        app.color = [200, 10, 10];
        app.color2 = [10, 10, 200];
        app.gradient_from_alpha = 100.0;
        app.gradient_to_alpha = 100.0;
        app.gradient_from = Some((0.0, 0.0));
        app.apply_gradient(200.0, 0.0);
        let pixels = app.doc.composite().unwrap();
        let at = |x: i64| {
            let o = (x * 4) as usize;
            [pixels[o], pixels[o + 1], pixels[o + 2]]
        };
        assert_eq!(at(0), [200, 10, 10]);
        assert_eq!(at(900), [10, 10, 200]);
    }

    #[test]
    fn crop_applies_and_undo_restores_the_canvas() {
        let mut app = GuazzoApp::blank_app();
        app.crop_rect = Some([10.0, 20.0, 300.0, 200.0]);
        app.apply_crop();
        assert_eq!((app.doc.width, app.doc.height), (300, 200));
        app.undo();
        assert_eq!((app.doc.width, app.doc.height), (1024, 768));
    }

    #[test]
    fn mask_editing_hides_then_eraser_reveals() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Paint");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(0, 0, 1, 1, &[200, 20, 20, 255])
            .unwrap();
        app.add_layer_mask(false);
        app.color = [0, 0, 0];
        app.brush_size = 5.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;
        app.paint(50.0, 50.0, None);
        let red = app
            .doc
            .find(layer)
            .unwrap()
            .mask
            .as_ref()
            .unwrap()
            .pixel(50, 50);
        assert_eq!(red, Some([255, 255, 255, 255]));
        app.tool = Tool::Eraser;
        app.paint(50.0, 50.0, None);
        let red = app
            .doc
            .find(layer)
            .unwrap()
            .mask
            .as_ref()
            .unwrap()
            .pixel(50, 50);
        assert_eq!(red, Some([0, 0, 0, 255]));
    }

    #[test]
    fn group_selected_layer_nests_and_undo_restores_root() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Nested");
        app.active = layer;
        let before = app.doc.layer_count();
        app.group_selected_layer();
        let group = app.active;
        assert_eq!(app.doc.find(group).unwrap().kind, LayerKind::Group);
        assert_eq!(app.doc.parent_of(layer), Some(Some(group)));
        assert_eq!(app.doc.layer_count(), before + 1);
        assert!(app.history.undo(&mut app.doc));
        assert!(app.doc.find(group).is_none());
        assert_eq!(app.doc.parent_of(layer), Some(None));
    }

    #[test]
    fn new_group_is_empty_and_ungroup_releases_children() {
        let mut app = GuazzoApp::blank_app();
        app.active = app.doc.add_layer("Inside");
        app.group_selected_layer();
        let group = app.active;
        let child = app.doc.add_layer_to(group, "Child").unwrap();
        assert_eq!(app.doc.layer_ids_in(Some(group)).len(), 2);
        assert!(app.doc.layer_ids_in(Some(group)).contains(&child));
        let rows = app.layer_rows();
        let group_at = rows.iter().position(|(id, _)| *id == group).unwrap();
        let child_at = rows.iter().position(|(id, _)| *id == child).unwrap();
        assert!(group_at < child_at);
        app.active = group;
        app.ungroup_selected_layer();
        assert!(app.doc.find(group).is_none());
        assert_eq!(app.doc.parent_of(child), Some(None));
        assert!(app.history.undo(&mut app.doc));
        assert_eq!(app.doc.parent_of(child), Some(Some(group)));
    }

    #[test]
    fn move_into_and_out_of_a_group_is_undoable() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Wrapped");
        app.active = layer;
        app.group_selected_layer();
        let group = app.active;
        let other = app.doc.add_layer("Other");
        app.active = other;
        app.move_layer_into_group(group);
        assert_eq!(app.doc.parent_of(other), Some(Some(group)));
        assert!(app.history.undo(&mut app.doc));
        assert_eq!(app.doc.parent_of(other), Some(None));
        assert!(app.history.redo(&mut app.doc));
        assert_eq!(app.doc.parent_of(other), Some(Some(group)));
        app.active = other;
        app.move_layer_out_of_group();
        assert_eq!(app.doc.parent_of(other), Some(None));
        assert!(app.history.undo(&mut app.doc));
        assert_eq!(app.doc.parent_of(other), Some(Some(group)));
    }

    #[test]
    fn raise_and_delete_layers_are_undoable() {
        let mut app = GuazzoApp::blank_app();
        let top = app.doc.add_layer("Top");
        let mid = app.doc.add_layer("Mid");
        app.active = mid;
        let before = app.doc.layer_ids_in(None);
        app.move_layer(-1);
        assert_ne!(app.doc.layer_ids_in(None), before);
        assert!(app.history.undo(&mut app.doc));
        assert_eq!(app.doc.layer_ids_in(None), before);
        app.active = mid;
        app.delete_layer();
        assert!(app.doc.find(mid).is_none());
        assert!(app.history.undo(&mut app.doc));
        assert!(app.doc.find(mid).is_some());
        assert_eq!(app.doc.find(top).unwrap().name, "Top");
    }

    #[test]
    fn duplicate_layer_copies_pixels_and_undo_removes_the_copy() {
        let mut app = GuazzoApp::blank_app();
        let src = app.doc.add_layer("Source");
        app.doc
            .find_mut(src)
            .unwrap()
            .grid
            .write_rect(2, 2, 1, 1, &[12, 34, 56, 255])
            .unwrap();
        app.active = src;
        app.duplicate_layer();
        let copy = app.active;
        assert_ne!(copy, src);
        assert_eq!(app.doc.layer_count(), 3);
        assert_eq!(
            app.doc.find(copy).unwrap().grid.pixel(2, 2),
            Some([12, 34, 56, 255])
        );
        assert!(app.history.undo(&mut app.doc));
        assert!(app.doc.find(copy).is_none());
    }

    #[test]
    fn editing_untouched_multi_run_text_keeps_its_runs() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Text");
        let recipe = serde_json::json!({
            "lines": [
                [{ "text": "AB", "bold": true, "font": "Arial" }],
                [{ "text": "CD", "italic": true, "font": "Arial" }]
            ],
            "x": 4.0, "y": 4.0, "w": 80.0, "h": 60.0,
            "size": 24.0, "color": [0, 0, 0], "align": "left"
        });
        app.doc.find_mut(id).unwrap().text_data = Some(recipe);
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .write_rect(10, 10, 1, 1, &[7, 8, 9, 255])
            .unwrap();
        app.active = id;
        let history_before = app.history.position();
        app.edit_text_layer();
        app.apply_text();
        let kept_pixel = app.doc.find(id).unwrap().grid.pixel(10, 10);
        assert_eq!(kept_pixel, Some([7, 8, 9, 255]));
        assert_eq!(app.history.position(), history_before);
        let lines = app
            .doc
            .find(id)
            .and_then(|l| l.text_data.as_ref())
            .and_then(|m| m.get("lines"))
            .and_then(|v| v.as_array())
            .cloned()
            .expect("recipe lines");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0]["text"], "AB");
        assert_eq!(lines[0][0]["bold"], true);
        assert_eq!(lines[1][0]["text"], "CD");
        assert_eq!(lines[1][0]["italic"], true);
    }

    #[test]
    fn run_editor_opens_the_text_layer_being_edited() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Edited");
        app.doc.find_mut(id).unwrap().text_data = Some(serde_json::json!({
            "lines": [[{ "text": "K", "font": "Arial" }]],
            "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0,
            "size": 20.0, "color": [0, 0, 0], "align": "left"
        }));
        app.text.editing = Some(id);
        app.active = app.doc.layer_ids_in(None)[0];
        app.open_text_runs();
        assert_eq!(app.runs.layer, Some(id));
        assert_eq!(app.active, id);
        assert!(app.runs.open);
    }

    #[test]
    fn run_editor_round_trips_per_run_styles() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Rich");
        app.doc.find_mut(id).unwrap().text_data = Some(serde_json::json!({
            "lines": [[
                { "text": "AA", "font": "Arial", "size": 20.0, "color": [200, 10, 10] },
                { "text": "BB", "font": "Georgia", "size": 12.0, "color": [10, 180, 10] }
            ]],
            "x": 2.0, "y": 3.0, "w": 90.0, "h": 40.0,
            "size": 20.0, "color": [200, 10, 10], "align": "left"
        }));
        app.active = id;
        app.open_text_runs();
        assert!(app.runs.open);
        assert_eq!(app.runs.lines[0][1].size, 12.0);
        assert_eq!(app.runs.lines[0][1].color, [10, 180, 10]);
        app.runs.lines[0][0].text = "A1".into();
        app.runs.lines[0][1].bold = true;
        app.apply_text_runs();
        let segs = app
            .doc
            .find(id)
            .and_then(|l| l.text_data.as_ref())
            .and_then(|m| m.get("lines"))
            .and_then(|v| v.as_array())
            .cloned()
            .expect("recipe lines");
        assert_eq!(segs[0][0]["text"], "A1");
        assert_eq!(segs[0][0]["size"].as_f64(), Some(20.0));
        assert_eq!(segs[0][0]["color"][0].as_u64(), Some(200));
        assert_eq!(segs[0][1]["bold"].as_bool(), Some(true));
        assert_eq!(segs[0][1]["size"].as_f64(), Some(12.0));
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Edit Text Runs")
        );
    }

    #[test]
    fn new_multiline_text_records_real_line_breaks() {
        let mut app = GuazzoApp::blank_app();
        app.open_text(2.0, 3.0);
        app.text.content = "One\nTwo".into();
        app.apply_text();
        let lines = app
            .doc
            .find(app.active)
            .and_then(|l| l.text_data.as_ref())
            .and_then(|m| m.get("lines"))
            .and_then(|v| v.as_array())
            .cloned()
            .expect("recipe lines");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0]["text"], "One");
        assert_eq!(lines[1][0]["text"], "Two");
    }

    #[test]
    fn text_style_font_and_decorations_round_trip() {
        let mut app = GuazzoApp::blank_app();
        app.text.content = "Styled".into();
        app.text.size = 28.0;
        app.text.underline = true;
        app.text.strike = true;
        app.text.font = "Georgia".into();
        app.text.x = 3.0;
        app.text.y = 3.0;
        app.apply_text();
        let seg = app
            .doc
            .find(app.active)
            .and_then(|l| l.text_data.as_ref())
            .and_then(|m| m.get("lines"))
            .and_then(|v| v.as_array())
            .and_then(|lines| lines.first())
            .and_then(|line| line.as_array())
            .and_then(|segs| segs.first())
            .cloned()
            .expect("styled segment");
        assert_eq!(seg.get("underline").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(seg.get("strike").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(seg.get("font").and_then(|v| v.as_str()), Some("Georgia"));
        app.edit_text_layer();
        assert!(app.text.underline && app.text.strike);
        assert_eq!(app.text.font, "Georgia");
    }

    #[test]
    fn text_wrap_reflows_and_is_recorded_in_the_recipe() {
        let long = "wrapping text across several words makes a wide line";
        let auto = rasterize_text(
            long,
            24.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            "Arial",
            None,
        )
        .unwrap();
        let wrapped = rasterize_text(
            long,
            24.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            "Arial",
            Some(120.0),
        )
        .unwrap();
        assert!(wrapped.width < auto.width);
        assert!(wrapped.height > auto.height);
        let mut app = GuazzoApp::blank_app();
        app.text.content = long.into();
        app.text.size = 24.0;
        app.text.wrap = Some(120.0);
        app.text.x = 4.0;
        app.text.y = 4.0;
        app.apply_text();
        let meta = app
            .doc
            .find(app.active)
            .and_then(|l| l.text_data.as_ref())
            .expect("text recipe");
        assert_eq!(meta.get("wrap").and_then(|v| v.as_f64()), Some(120.0));
        assert_eq!(meta.get("w").and_then(|v| v.as_f64()), Some(120.0));
        app.edit_text_layer();
        assert_eq!(app.text.wrap, Some(120.0));
    }

    #[test]
    fn canvas_session_reopen_keeps_every_run_and_ghosts_nothing() {
        fn ink_pixel(
            app: &GuazzoApp,
            id: LayerId,
            x: i64,
            y: i64,
            w: i64,
            h: i64,
        ) -> Option<(i64, i64)> {
            let mut buf = vec![0u8; (w * h * 4) as usize];
            app.doc
                .find(id)?
                .grid
                .read_rect(x, y, w, h, &mut buf)
                .ok()?;
            let mut found = None;
            for row in 0..h {
                for col in 0..w {
                    let o = ((row * w + col) * 4) as usize;
                    if buf[o + 3] > 0 {
                        found = Some((x + col, y + row));
                    }
                }
            }
            found
        }

        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Rich");
        app.doc.find_mut(id).unwrap().text_data = Some(serde_json::json!({
            "lines": [
                [
                    { "text": "AB", "bold": true, "font": "Arial" },
                    { "text": "XY", "italic": true, "font": "Arial" }
                ],
                [{ "text": "CD", "font": "Arial" }]
            ],
            "x": 10.0, "y": 20.0, "w": 120.0, "h": 40.0,
            "size": 24.0, "color": [10, 20, 30], "align": "left", "angle": 30.0
        }));
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .write_rect(12, 22, 1, 1, &[9, 9, 9, 255])
            .unwrap();
        app.open_text_session(id);
        let session = app.text_session.as_ref().expect("session");
        // Every run of every line is in the editable string.
        assert_eq!(session.text, "ABXY\nCD");
        // The layer being edited is hidden from the composite while live.
        let composite = app.composite_without_text_session().unwrap();
        let at = ((22 * app.doc.width + 12) * 4) as usize;
        assert_ne!(composite[at], 9);
        assert!(app.doc.find(id).unwrap().visible);
        // Hidden or fully transparent text cannot be clicked open.
        app.doc.find_mut(id).unwrap().visible = false;
        assert_eq!(app.text_layer_at(15.0, 25.0), None);
        app.doc.find_mut(id).unwrap().visible = true;
        app.doc.find_mut(id).unwrap().opacity = 0.0;
        assert_eq!(app.text_layer_at(15.0, 25.0), None);
        app.doc.find_mut(id).unwrap().opacity = 1.0;
        assert_eq!(app.text_layer_at(15.0, 25.0), Some(id));
        // Committing unchanged text writes the original runs back.
        app.commit_text_session();
        let meta = app.doc.find(id).unwrap().text_data.clone().expect("recipe");
        let lines = meta["lines"].as_array().expect("lines");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].as_array().map(Vec::len), Some(2));
        assert_eq!(lines[0][0]["text"], "AB");
        assert_eq!(lines[0][0]["bold"], true);
        assert_eq!(lines[0][1]["text"], "XY");
        assert_eq!(lines[0][1]["italic"], true);
        assert_eq!(lines[1][0]["text"], "CD");
        assert_eq!(meta["angle"].as_f64(), Some(30.0));
        assert_eq!(meta["x"].as_f64(), Some(10.0));
        assert_eq!(meta["y"].as_f64(), Some(20.0));
        assert_eq!(app.doc.layer_count(), 2);
        // Shrinking the text clears the pixels the old raster baked in.
        let ink = ink_pixel(&app, id, 0, 0, 220, 220).expect("old ink");
        app.open_text_session(id);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "A".into();
        }
        app.commit_text_session();
        let after = app
            .doc
            .find(id)
            .unwrap()
            .grid
            .pixel(ink.0, ink.1)
            .unwrap_or([0, 0, 0, 0]);
        assert_eq!(after[3], 0, "old glyph pixels survived the shrink");
        let shrunk = app.doc.find(id).unwrap().text_data.clone().expect("recipe");
        assert_eq!(shrunk["lines"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn canvas_text_session_gates_global_shortcuts() {
        let ctx = egui::Context::default();
        let press = |key: egui::Key, modifiers: egui::Modifiers| egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let mut app = GuazzoApp::blank_app();
        assert!(!app.text_editing(&ctx));
        app.begin_text_point(20.0, 20.0);
        assert!(app.text_editing(&ctx));
        // Regression: a focused numeric DragValue (focus is sticky) must not
        // gate global shortcuts. Only real caret fields do.
        ctx.memory_mut(|m| m.request_focus(egui::Id::new("dummy_drag_value")));
        assert!(ctx.wants_keyboard_input());
        app.cancel_text_session();
        assert!(!app.text_editing(&ctx));
        app.text.open = true;
        assert!(app.text_editing(&ctx));
        app.text.open = false;
        app.runs.open = true;
        assert!(app.text_editing(&ctx));
        app.runs.open = false;

        // A registered caret field (the note editor, the font box, ...) owns
        // the keyboard even with no canvas session, so Q must not toggle
        // Quick Mask while it is focused.
        let field = egui::Id::new("note_field");
        app.register_text_field(field);
        app.rotate_text_fields();
        ctx.memory_mut(|m| m.request_focus(field));
        assert!(app.text_editing(&ctx));
        let mut focused = None;
        let _ = ctx.run(press(egui::Key::Q, egui::Modifiers::NONE), |ctx| {
            if focused.is_none() {
                let typing = app.text_editing(ctx);
                app.handle_global_shortcuts(ctx, typing);
                focused = Some((typing, app.quick_mask));
            }
        });
        assert_eq!(focused, Some((true, false)));

        // Once focus leaves the caret field, shortcuts work again.
        ctx.memory_mut(|m| m.request_focus(egui::Id::new("some_drag_value")));
        assert!(!app.text_editing(&ctx));
        let mut unfocused = None;
        let _ = ctx.run(press(egui::Key::Q, egui::Modifiers::NONE), |ctx| {
            if unfocused.is_none() {
                let typing = app.text_editing(ctx);
                app.handle_global_shortcuts(ctx, typing);
                unfocused = Some((typing, app.quick_mask));
            }
        });
        assert_eq!(unfocused, Some((false, true)));

        // The real widgets register themselves: drive the note editor body
        // through an actual egui frame, then check that its registered id gates
        // shortcuts when focused. The toolbar font control is now a dropdown,
        let mut widgets = GuazzoApp::blank_app();
        widgets.tool = Tool::Text;
        widgets.notes.push(NotePin {
            x: 0.0,
            y: 0.0,
            text: String::new(),
        });
        widgets.note_open = Some(0);
        let widget_ctx = egui::Context::default();
        let _ = widget_ctx.run(egui::RawInput::default(), |ctx| {
            egui::TopBottomPanel::top("opts").show(ctx, |ui| {
                widgets.toolbar_controls(ui, 0);
            });
            egui::Window::new("Note 1").show(ctx, |ui| {
                widgets.note_editor_ui(ui, 0);
            });
        });
        widgets.rotate_text_fields();
        assert!(
            !widgets.text_fields_last.is_empty(),
            "the note editor must register its caret field: {:?}",
            widgets.text_fields_last
        );
        for id in widgets.text_fields_last.clone() {
            widget_ctx.memory_mut(|m| m.request_focus(id));
            assert!(widgets.text_editing(&widget_ctx));
        }

        // Any tab/document switch drops the live session.
        app.begin_text_point(5.0, 5.0);
        app.text_press = Some((1.0, 1.0));
        app.blank_current();
        assert!(app.text_session.is_none());
        assert!(app.text_press.is_none());
        let tab = GuazzoApp::blank_app().capture_tab();
        app.begin_text_point(6.0, 6.0);
        app.apply_tab(tab);
        assert!(app.text_session.is_none());
        assert!(!app.text_editing(&ctx));
    }

    #[test]
    fn canvas_text_enter_commits_and_escape_cancels() {
        // The overlay's key wiring, evaluated the way the canvas does.
        let ctx = egui::Context::default();
        // egui reads the frame-level modifier state for shortcuts, so both the
        // event and the raw input carry the modifiers.
        let press = |key: egui::Key, modifiers: egui::Modifiers| egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let mut commit = None;
        let _ = ctx.run(press(egui::Key::Enter, egui::Modifiers::NONE), |ctx| {
            if commit.is_none() {
                commit = Some((
                    GuazzoApp::text_commit_requested(ctx, true),
                    GuazzoApp::text_commit_requested(ctx, false),
                ));
            }
        });
        // Enter commits only while the canvas editor is focused: the same key
        // in a note/font/hex field must never commit the session.
        assert_eq!(commit, Some((true, false)));
        let mut shift_enter = None;
        let _ = ctx.run(press(egui::Key::Enter, egui::Modifiers::SHIFT), |ctx| {
            if shift_enter.is_none() {
                shift_enter = Some(GuazzoApp::text_commit_requested(ctx, true));
            }
        });
        assert_eq!(shift_enter, Some(false), "Shift+Enter must insert a line");
        let mut escape = None;
        let _ = ctx.run(press(egui::Key::Escape, egui::Modifiers::NONE), |ctx| {
            if escape.is_none() {
                escape = Some((
                    GuazzoApp::text_cancel_requested(ctx, true),
                    GuazzoApp::text_cancel_requested(ctx, false),
                ));
            }
        });
        // Escape only cancels while the canvas editor owns the keyboard.
        assert_eq!(escape, Some((true, false)));

        // An open popup keeps both keys for itself.
        let menu_id = egui::Id::new("toolbar_menu");
        egui::Popup::open_id(&ctx, menu_id);
        let mut popup = None;
        let _ = ctx.run(press(egui::Key::Enter, egui::Modifiers::NONE), |ctx| {
            if popup.is_none() {
                popup = Some((
                    GuazzoApp::text_commit_requested(ctx, true),
                    GuazzoApp::text_cancel_requested(ctx, true),
                ));
            }
        });
        assert_eq!(popup, Some((false, false)));
        egui::Popup::close_id(&ctx, menu_id);

        // A real TextEdit with the overlay's id: egui clears text-edit focus on
        // Escape before the frame runs (the default EventFilter does not claim
        // Escape), so cancelling has to rely on the remembered focus.
        let overlay_id = GuazzoApp::text_overlay_id();
        let mut buffer = String::from("Hello");
        let mut session_app = GuazzoApp::blank_app();
        session_app.begin_text_point(10.0, 10.0);
        if let Some(session) = session_app.text_session.as_mut() {
            session.text = buffer.clone();
            session.focus_requested = true;
        }
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = ui.add(egui::TextEdit::multiline(&mut buffer).id(overlay_id));
                resp.request_focus();
                // What update records at the end of a frame.
                session_app.last_focused_id = ctx.memory(|m| m.focused());
            });
        });
        assert!(ctx.memory(|m| m.has_focus(overlay_id)));
        assert_eq!(session_app.last_focused_id, Some(overlay_id));
        if let Some(session) = session_app.text_session.as_mut() {
            // Exactly what the overlay records at the end of a focused frame.
            session.had_focus = true;
        }
        let mut escape_frame = None;
        let _ = ctx.run(press(egui::Key::Escape, egui::Modifiers::NONE), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = ui.add(egui::TextEdit::multiline(&mut buffer).id(overlay_id));
                if escape_frame.is_some() {
                    return;
                }
                let (focused_now, cancel) = {
                    let session = session_app.text_session.as_ref().expect("session");
                    let editor_focused = GuazzoApp::text_overlay_focused(session, &resp);
                    (
                        resp.has_focus(),
                        GuazzoApp::text_cancel_requested(ctx, editor_focused),
                    )
                };
                escape_frame = Some((focused_now, cancel));
                if cancel {
                    session_app.cancel_text_session();
                }
            });
        });
        let (focused_now, cancelled) = escape_frame.expect("escape frame");
        assert!(!focused_now, "egui clears text-edit focus on Escape");
        assert!(cancelled, "the remembered focus must still cancel");
        assert!(session_app.text_session.is_none());

        // Escape pressed in another text field (the toolbar font box) must not
        // be mistaken for the overlay's own Escape: egui clears that field's
        // focus too, so the overlay must not reclaim the keyboard and cancel
        // the in-progress text.
        let font_id = egui::Id::new("font_field");
        let mut font_buffer = String::from("Arial");
        let mut buffer = String::from("Keep me");
        let mut field_app = GuazzoApp::blank_app();
        field_app.begin_text_point(10.0, 10.0);
        if let Some(session) = field_app.text_session.as_mut() {
            session.text = buffer.clone();
            session.focus_requested = true;
            session.had_focus = false;
        }
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let font = ui.add(egui::TextEdit::singleline(&mut font_buffer).id(font_id));
                font.request_focus();
                let _ = ui.add(egui::TextEdit::multiline(&mut buffer).id(overlay_id));
                field_app.last_focused_id = ctx.memory(|m| m.focused());
            });
        });
        assert_eq!(field_app.last_focused_id, Some(font_id));
        let mut field_frame = None;
        let _ = ctx.run(press(egui::Key::Escape, egui::Modifiers::NONE), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = ui.add(egui::TextEdit::singleline(&mut font_buffer).id(font_id));
                let overlay = ui.add(egui::TextEdit::multiline(&mut buffer).id(overlay_id));
                if field_frame.is_some() {
                    return;
                }
                if GuazzoApp::text_overlay_should_reclaim(
                    ctx,
                    field_app.last_focused_id,
                    overlay_id,
                ) {
                    overlay.request_focus();
                }
                let (focused_now, cancel) = {
                    let session = field_app.text_session.as_ref().expect("session");
                    let editor_focused = GuazzoApp::text_overlay_focused(session, &overlay);
                    (
                        overlay.has_focus(),
                        GuazzoApp::text_cancel_requested(ctx, editor_focused),
                    )
                };
                field_frame = Some((focused_now, cancel));
                if cancel {
                    field_app.cancel_text_session();
                }
            });
        });
        let (focused_now, cancelled) = field_frame.expect("font field frame");
        assert!(!focused_now, "the overlay must not reclaim the keyboard");
        assert!(!cancelled, "Escape in the font field must not cancel");
        assert!(ctx.memory(|m| m.focused()).is_none());
        let kept = field_app.text_session.expect("session survives");
        assert_eq!(kept.text, "Keep me");

        // Enter still commits when egui has cleared the focus but the session
        // remembers that it owned the keyboard.
        let mut buffer = String::from("Hello");
        session_app.begin_text_point(10.0, 10.0);
        if let Some(session) = session_app.text_session.as_mut() {
            session.text = buffer.clone();
            session.had_focus = true;
        }
        ctx.memory_mut(|m| m.surrender_focus(overlay_id));
        let mut enter_frame = None;
        let _ = ctx.run(press(egui::Key::Enter, egui::Modifiers::NONE), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = ui.add(egui::TextEdit::multiline(&mut buffer).id(overlay_id));
                if enter_frame.is_some() {
                    return;
                }
                let (focused_now, commit) = {
                    let session = session_app.text_session.as_ref().expect("session");
                    let editor_focused = GuazzoApp::text_overlay_focused(session, &resp);
                    (
                        resp.has_focus(),
                        GuazzoApp::text_commit_requested(ctx, editor_focused),
                    )
                };
                enter_frame = Some((focused_now, commit));
                if commit {
                    session_app.commit_text_session();
                }
            });
        });
        assert_eq!(enter_frame, Some((false, true)));
        assert!(session_app.text_session.is_none());
        assert!(session_app
            .doc
            .find(session_app.active)
            .and_then(|layer| layer.text_data.as_ref())
            .is_some());

        // The commit and cancel paths themselves.
        let mut app = GuazzoApp::blank_app();
        app.begin_text_point(30.0, 30.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Hello".into();
        }
        app.commit_text_session();
        assert!(app.text_session.is_none());
        let created = app.active;
        let seg = app
            .doc
            .find(created)
            .and_then(|l| l.text_data.as_ref())
            .and_then(|m| m.get("lines"))
            .and_then(|v| v.as_array())
            .and_then(|lines| lines.first())
            .and_then(|line| line.as_array())
            .and_then(|segs| segs.first())
            .and_then(|seg| seg.get("text"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        assert_eq!(seg.as_deref(), Some("Hello"));
        let count = app.doc.layer_count();
        let history = app.history.position();
        app.begin_text_point(40.0, 40.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Discard".into();
        }
        app.cancel_text_session();
        assert!(app.text_session.is_none());
        assert_eq!(app.doc.layer_count(), count);
        assert_eq!(app.history.position(), history);

        // Switching and closing tabs drop the session with the document.
        let mut tabs = GuazzoApp::blank_app();
        tabs.tabs.push(Some(GuazzoApp::blank_app().capture_tab()));
        tabs.begin_text_point(1.0, 1.0);
        tabs.switch_tab(1);
        assert!(tabs.text_session.is_none());
        let mut closing = GuazzoApp::blank_app();
        closing
            .tabs
            .push(Some(GuazzoApp::blank_app().capture_tab()));
        closing.begin_text_point(2.0, 2.0);
        closing.close_tab(0);
        assert!(closing.text_session.is_none());
    }

    #[test]
    fn canvas_click_makes_point_text_and_drag_makes_paragraph_text() {
        // Click versus drag is a screen-space distance on the longer axis:
        // 3 document px at 1x is a click, at 2x it is a box, and one axis is
        // enough to count as a drag.
        assert!(!GuazzoApp::text_drag_is_box(
            (10.0, 10.0),
            (13.0, 10.0),
            1.0
        ));
        assert!(GuazzoApp::text_drag_is_box((10.0, 10.0), (13.0, 10.0), 2.0));
        assert!(GuazzoApp::text_drag_is_box((10.0, 10.0), (30.0, 10.0), 1.0));
        assert!(!GuazzoApp::text_drag_is_box(
            (10.0, 10.0),
            (30.0, 30.0),
            0.1
        ));

        // The release handler that consumes a pending press.
        let mut press = GuazzoApp::blank_app();
        press.finish_text_press((10.0, 10.0), None, 1.0);
        assert!(press.text_session.as_ref().expect("session").wrap.is_none());
        press.cancel_text_session();
        press.finish_text_press((10.0, 10.0), Some((80.0, 60.0)), 1.0);
        assert_eq!(
            press.text_session.as_ref().expect("session").wrap,
            Some(70.0)
        );
        press.cancel_text_session();
        press.finish_text_press((10.0, 10.0), Some((13.0, 10.0)), 1.0);
        assert!(press.text_session.as_ref().expect("session").wrap.is_none());
        press.cancel_text_session();

        let mut app = GuazzoApp::blank_app();
        app.begin_text_point(5.0, 5.0);
        assert!(app.text_session.as_ref().unwrap().wrap.is_none());
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Point".into();
        }
        app.commit_text_session();
        let point = app.doc.find(app.active).unwrap().text_data.clone().unwrap();
        assert!(point.get("wrap").is_none());
        assert!(point["w"].as_f64().unwrap() > 0.0);

        app.begin_text_paragraph(5.0, 5.0, 120.0, 40.0);
        assert_eq!(app.text_session.as_ref().unwrap().wrap, Some(120.0));
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Paragraph text that wraps onto lines".into();
        }
        app.commit_text_session();
        let para = app.doc.find(app.active).unwrap().text_data.clone().unwrap();
        assert_eq!(para["wrap"].as_f64(), Some(120.0));
        assert_eq!(para["w"].as_f64(), Some(120.0));
    }

    #[test]
    fn canvas_rotated_handles_hit_where_they_are_drawn() {
        let mut app = GuazzoApp::blank_app();
        app.begin_text_paragraph(100.0, 100.0, 100.0, 50.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Rotate".into();
            session.angle = 90.0;
        }
        let session = app.text_session.clone().expect("session");
        // Centre (150, 125); the drawn top-left corner rotates to (175, 75).
        assert_eq!(
            GuazzoApp::text_session_hit(&session, 175.0, 75.0, 1.0),
            Some(TextDragKind::TopLeft)
        );
        assert_ne!(
            GuazzoApp::text_session_hit(&session, 100.0, 100.0, 1.0),
            Some(TextDragKind::TopLeft)
        );
        app.commit_text_session();
        let meta = app.doc.find(app.active).unwrap().text_data.clone().unwrap();
        assert_eq!(meta["angle"].as_f64(), Some(90.0));

        // On a small box the grab radius shrinks with the box, so a click a
        // few pixels inside a corner is a body move, not the corner handle.
        let mut small = GuazzoApp::blank_app();
        small.begin_text_point(0.0, 0.0);
        if let Some(session) = small.text_session.as_mut() {
            session.w = 10.0;
            session.h = 10.0;
        }
        let session = small.text_session.clone().expect("session");
        assert_eq!(
            GuazzoApp::text_session_hit(&session, 0.0, 0.0, 1.0),
            Some(TextDragKind::TopLeft)
        );
        assert_eq!(
            GuazzoApp::text_session_hit(&session, 3.0, 3.0, 1.0),
            Some(TextDragKind::Move)
        );

        // A release that ended a rotate/the corner grip must never commit,
        // however far outside the overlay it happened to land.
        assert!(!GuazzoApp::text_release_should_commit(
            Some(TextDragKind::Rotate),
            true
        ));
        assert!(!GuazzoApp::text_release_should_commit(
            Some(TextDragKind::TopRight),
            true
        ));
        assert!(!GuazzoApp::text_release_should_commit(None, false));
        assert!(GuazzoApp::text_release_should_commit(None, true));

        // Real frame ordering: the overlay's drag step runs before the release
        // handler, so a release frame must keep the handle drag visible for it.
        let mut drag_app = GuazzoApp::blank_app();
        drag_app.begin_text_paragraph(10.0, 10.0, 80.0, 40.0);
        let mut session = drag_app.text_session.clone().expect("session");
        session.drag = Some(TextDragKind::Rotate);
        GuazzoApp::step_text_drag(&mut session, egui::Vec2::ZERO, 1.0, None, false, true);
        assert_eq!(
            session.drag,
            Some(TextDragKind::Rotate),
            "a release frame must keep the drag for the release handler"
        );
        assert!(!GuazzoApp::text_release_should_commit(session.drag, true));
        session.drag = Some(TextDragKind::BottomRight);
        GuazzoApp::step_text_drag(&mut session, egui::Vec2::ZERO, 1.0, None, false, true);
        assert_eq!(session.drag, Some(TextDragKind::BottomRight));
        assert!(!GuazzoApp::text_release_should_commit(session.drag, true));
        // The next frame has no release event, so a lost mouse-up clears it.
        GuazzoApp::step_text_drag(&mut session, egui::Vec2::ZERO, 1.0, None, false, false);
        assert!(session.drag.is_none());
        // While the pointer is down the drag moves the box; a plain
        // click-outside with no handle still commits.
        session.drag = Some(TextDragKind::Move);
        GuazzoApp::step_text_drag(&mut session, egui::vec2(5.0, 0.0), 1.0, None, true, false);
        assert_eq!(session.x, 15.0);
        assert!(GuazzoApp::text_release_should_commit(None, true));
    }

    #[test]
    fn canvas_empty_commit_leaves_the_layer_untouched() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Keep");
        app.doc.find_mut(id).unwrap().text_data = Some(serde_json::json!({
            "lines": [[{ "text": "Keep", "font": "Arial" }]],
            "x": 3.0, "y": 4.0, "w": 60.0, "h": 20.0,
            "size": 20.0, "color": [0, 0, 0], "align": "left", "wrap": 60.0
        }));
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .write_rect(5, 6, 1, 1, &[1, 2, 3, 255])
            .unwrap();
        let recipe = app.doc.find(id).unwrap().text_data.clone();
        let history = app.history.position();
        let count = app.doc.layer_count();
        app.open_text_session(id);
        if let Some(session) = app.text_session.as_mut() {
            session.text.clear();
        }
        app.commit_text_session();
        assert!(app.text_session.is_none());
        assert_eq!(
            app.doc.find(id).unwrap().grid.pixel(5, 6),
            Some([1, 2, 3, 255])
        );
        assert_eq!(app.doc.find(id).unwrap().text_data, recipe);
        assert_eq!(app.history.position(), history);
        assert_eq!(app.doc.layer_count(), count);

        // An unchanged commit is a true no-op: no re-stamp, no undo entry.
        app.open_text_session(id);
        app.commit_text_session();
        assert_eq!(app.history.position(), history);
        assert_eq!(app.doc.find(id).unwrap().text_data, recipe);
        assert_eq!(
            app.doc.find(id).unwrap().grid.pixel(5, 6),
            Some([1, 2, 3, 255])
        );

        // A real move still commits, and its undo entry budgets exactly the
        // two document snapshots it holds instead of claiming zero bytes.
        let doc_before_move = app.doc.clone();
        let bytes_before = app.history.bytes();
        app.open_text_session(id);
        if let Some(session) = app.text_session.as_mut() {
            session.x += 10.0;
        }
        app.commit_text_session();
        assert_eq!(app.history.position(), history + 1);
        let expected = GuazzoApp::document_snapshot_bytes(&doc_before_move)
            + GuazzoApp::document_snapshot_bytes(&app.doc);
        assert_eq!(app.history.bytes() - bytes_before, expected);
        assert!(expected > 0);
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Edit Text")
        );

        // A real rotation commits; re-committing the same geometry is a no-op.
        app.open_text_session(id);
        if let Some(session) = app.text_session.as_mut() {
            session.angle = 15.0;
        }
        app.commit_text_session();
        let rotated = app.history.position();
        assert_eq!(rotated, history + 2);
        app.open_text_session(id);
        if let Some(session) = app.text_session.as_mut() {
            session.angle = 15.0;
            session.x = 13.0;
        }
        app.commit_text_session();
        assert_eq!(app.history.position(), rotated);

        // The dialog and runs commits budget their two snapshots as well.
        let meta = app.doc.find(id).unwrap().text_data.clone().expect("recipe");
        app.text.editing = Some(id);
        app.text.content = "Keep two".into();
        app.text.size = 20.0;
        app.text.color = [0, 0, 0];
        app.text.font = "Arial".into();
        app.text.align = TextAlign::Left;
        app.text.wrap = Some(60.0);
        app.text.x = meta["x"].as_f64().unwrap();
        app.text.y = meta["y"].as_f64().unwrap();
        app.text.original_lines = None;
        app.text.original_content.clear();
        let dialog_before = app.doc.clone();
        let before_dialog = app.history.bytes();
        app.apply_text();
        let expected = GuazzoApp::document_snapshot_bytes(&dialog_before)
            + GuazzoApp::document_snapshot_bytes(&app.doc);
        assert_eq!(app.history.bytes() - before_dialog, expected);
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Edit Text")
        );

        app.open_text_runs();
        app.runs.lines[0][0].text = "Runs".into();
        let runs_before = app.doc.clone();
        let before_runs = app.history.bytes();
        app.apply_text_runs();
        let expected = GuazzoApp::document_snapshot_bytes(&runs_before)
            + GuazzoApp::document_snapshot_bytes(&app.doc);
        assert_eq!(app.history.bytes() - before_runs, expected);
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Edit Text Runs")
        );

        // A failed stamp in the dialog path restores the layer and leaves the
        // dialog open for the user to fix the position.
        let width = app.doc.width;
        let recipe_before = app.doc.find(id).unwrap().text_data.clone();
        let pixels_before = app.doc.find(id).unwrap().grid.pixel(5, 6);
        let entries_before = app.history.position();
        app.text.editing = Some(id);
        app.text.open = true;
        app.text.content = "Off canvas".into();
        app.text.wrap = Some(60.0);
        app.text.x = (width + 400) as f64;
        app.text.y = 10.0;
        app.text.original_lines = None;
        app.text.original_content.clear();
        app.apply_text();
        assert!(app.text.open, "dialog stays open after a failed stamp");
        assert_eq!(app.doc.find(id).unwrap().text_data, recipe_before);
        assert_eq!(app.doc.find(id).unwrap().grid.pixel(5, 6), pixels_before);
        assert_eq!(app.history.position(), entries_before);
        app.text.open = false;

        // The same rollback for the runs editor.
        app.open_text_runs();
        app.runs.lines[0][0].text = "Off runs".into();
        app.runs.x = (width + 400) as f64;
        let recipe_before = app.doc.find(id).unwrap().text_data.clone();
        let pixels_before = app.doc.find(id).unwrap().grid.pixel(5, 6);
        let entries_before = app.history.position();
        app.apply_text_runs();
        assert!(app.runs.open, "runs editor stays open after a failed stamp");
        assert_eq!(app.doc.find(id).unwrap().text_data, recipe_before);
        assert_eq!(app.doc.find(id).unwrap().grid.pixel(5, 6), pixels_before);
        assert_eq!(app.history.position(), entries_before);
        app.runs.open = false;

        // A canvas commit whose raster lands entirely off the canvas is rolled
        // back: the session survives, and neither the layer nor history change.
        let entries = app.history.position();
        let pixel = app.doc.find(id).unwrap().grid.pixel(5, 6);
        app.open_text_session(app.active);
        if let Some(session) = app.text_session.as_mut() {
            session.x = (width + 300) as f32;
        }
        app.commit_text_session();
        assert!(
            app.text_session.is_some(),
            "session survives a failed stamp"
        );
        assert_eq!(app.history.position(), entries);
        assert_eq!(app.doc.find(id).unwrap().grid.pixel(5, 6), pixel);
        app.cancel_text_session();

        let before_offcanvas = app.doc.layer_count();
        app.begin_text_point((width + 200) as f32, 10.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Off".into();
        }
        app.commit_text_session();
        assert!(app.text_session.is_some());
        assert_eq!(app.doc.layer_count(), before_offcanvas);
        app.cancel_text_session();

        app.begin_text_point(8.0, 8.0);
        app.commit_text_session();
        assert!(app.text_session.is_none());
        assert_eq!(app.doc.layer_count(), before_offcanvas);
    }

    #[test]
    fn text_overlay_registers_the_session_font() {
        let ctx = egui::Context::default();
        let mut app = GuazzoApp::blank_app();
        app.begin_text_point(10.0, 10.0);
        let has_font = text_tool::font_data("Arial").is_some();

        // The registration frame: Context::add_font only binds the family for
        // the next frame, so this frame must still lay out with a bound family
        // or epaint panics. This is the crash when opening the text tool.
        let mut first = None;
        let mut laid_out = false;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if first.is_some() {
                    return;
                }
                let family = app.overlay_font_family(ctx, "Arial");
                assert_eq!(app.registered_text_fonts.contains("Arial"), has_font);
                // This is the layout that used to panic in epaint on the very
                // first frame ("FontFamily::Name is not bound to any fonts").
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    "Arial",
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::new(14.0, family.clone()),
                        ..Default::default()
                    },
                );
                let galley = ui.fonts(|f| f.layout_job(job));
                assert!(galley.size().x > 0.0);
                laid_out = true;
                first = Some(family.clone());
                assert_eq!(
                    family,
                    egui::FontFamily::Proportional,
                    "the registering frame must use a bound family"
                );
            });
        });
        assert!(laid_out, "the overlay layouter must run in the first frame");
        assert_eq!(first, Some(egui::FontFamily::Proportional));

        // A later frame sees the now-bound family and lays out with it.
        let second = app.overlay_font_family(&ctx, "Arial");
        if has_font {
            assert_eq!(second, egui::FontFamily::Name("Arial".into()));
        } else {
            assert_eq!(second, egui::FontFamily::Proportional);
        }
        let mut second_ax = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if second_ax.is_some() {
                    return;
                }
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    "Arial",
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::new(14.0, second.clone()),
                        ..Default::default()
                    },
                );
                second_ax = Some(ui.fonts(|f| f.layout_job(job)).size().x);
            });
        });
        assert!(second_ax.unwrap_or(0.0) > 0.0, "registered family lays out");

        // Asking again for the same family does not register it twice.
        let registered = app.registered_text_fonts.len();
        let again = app.overlay_font_family(&ctx, "Arial");
        assert_eq!(again, second);
        assert_eq!(app.registered_text_fonts.len(), registered);
    }

    #[test]
    fn explicit_newlines_survive_commit() {
        let mut app = GuazzoApp::blank_app();
        app.begin_text_point(10.0, 10.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "a\nb\nc".into();
            session.size = 20.0;
        }
        app.commit_text_session();
        let meta = app
            .doc
            .find(app.active)
            .and_then(|l| l.text_data.as_ref())
            .cloned()
            .expect("recipe");
        let lines = meta["lines"].as_array().expect("lines");
        assert_eq!(lines.len(), 3, "explicit lines must not be joined");
        for (i, expected) in ["a", "b", "c"].iter().enumerate() {
            assert_eq!(lines[i][0]["text"], *expected);
        }
        // The committed raster has to have three rows, not one wrapped one.
        let height = meta["h"].as_f64().expect("h");
        let line_height = 20.0 * 1.25;
        assert!(
            height >= line_height * 3.0 - 1.0,
            "raster height {height} is one line, not three"
        );
    }

    #[test]
    fn crlf_text_is_normalised_before_commit() {
        let mut app = GuazzoApp::blank_app();
        app.begin_text_point(10.0, 10.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "a\r\nb\r\nc".into();
            session.size = 18.0;
        }
        app.commit_text_session();
        let id = app.active;
        let meta = app
            .doc
            .find(id)
            .and_then(|l| l.text_data.as_ref())
            .cloned()
            .expect("recipe");
        let lines = meta["lines"].as_array().expect("lines");
        assert_eq!(lines.len(), 3);
        for (i, expected) in ["a", "b", "c"].iter().enumerate() {
            assert_eq!(lines[i][0]["text"], *expected, "CR must be stripped");
        }

        // The dialog path splits through the same normaliser.
        app.text.editing = Some(id);
        app.text.open = true;
        app.text.content = "x\r\ny".into();
        app.text.size = 18.0;
        app.text.wrap = None;
        app.text.x = 10.0;
        app.text.y = 10.0;
        app.text.original_lines = None;
        app.text.original_content.clear();
        app.apply_text();
        let meta = app
            .doc
            .find(id)
            .and_then(|l| l.text_data.as_ref())
            .cloned()
            .expect("recipe");
        let lines = meta["lines"].as_array().expect("lines");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0]["text"], "x");
        assert_eq!(lines[1][0]["text"], "y");
    }

    #[test]
    fn rotated_preview_key_and_visible_overlay_flag() {
        let mut app = GuazzoApp::blank_app();
        app.begin_text_point(10.0, 10.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Rotate".into();
            session.size = 24.0;
        }
        let session = app.text_session.clone().expect("session");
        // Angle zero keeps today's visible TextEdit overlay.
        assert!(!GuazzoApp::text_overlay_is_rotated(&session));
        let key = GuazzoApp::rotation_preview_key(&session);
        assert_eq!(key, GuazzoApp::rotation_preview_key(&session));

        let mut turned = session.clone();
        turned.angle = 45.0;
        assert!(GuazzoApp::text_overlay_is_rotated(&turned));
        assert_ne!(key, GuazzoApp::rotation_preview_key(&turned));

        let mut retyped = session.clone();
        retyped.text = "Rotated".into();
        assert_ne!(key, GuazzoApp::rotation_preview_key(&retyped));

        let mut restyled = session.clone();
        restyled.size = 30.0;
        assert_ne!(key, GuazzoApp::rotation_preview_key(&restyled));
    }

    #[test]
    fn rotated_preview_raster_matches_the_committed_raster() {
        let mut app = GuazzoApp::blank_app();
        app.begin_text_point(20.0, 30.0);
        if let Some(session) = app.text_session.as_mut() {
            session.text = "Same pixels".into();
            session.size = 22.0;
            session.angle = 35.0;
        }
        let session = app.text_session.clone().expect("session");
        // Exactly the input the overlay rasterizes for its rotated preview.
        let styled = GuazzoApp::session_styled_lines(&session, session.size);
        let preview = rasterize_runs(&styled, session.align, session.wrap).expect("preview");
        app.commit_text_session();
        let meta = app
            .doc
            .find(app.active)
            .and_then(|l| l.text_data.as_ref())
            .cloned()
            .expect("recipe");
        assert_eq!(meta["h"].as_f64(), Some(preview.height as f64));
        assert_eq!(meta["w"].as_f64(), Some(preview.width as f64));
        assert_eq!(meta["angle"].as_f64(), Some(35.0));
    }

    #[test]
    fn caret_position_advances_through_lines() {
        let caret = |text: &str, index: usize| {
            text_tool::caret_position(
                text,
                20.0,
                false,
                false,
                false,
                false,
                TextAlign::Left,
                "Arial",
                None,
                index,
            )
            .expect("caret")
        };
        let first = caret("ab", 0);
        let second = caret("ab", 1);
        let end = caret("ab", 2);
        assert_eq!(first.0, 2.0, "caret starts at the raster border");
        assert!(second.0 > first.0, "caret advances one glyph");
        assert!(end.0 > second.0, "caret reaches the line end");
        assert!(end.2 > 0.0);
        // A caret after an explicit newline sits on the next row.
        let next_line = caret("a\nb", 2);
        assert!(next_line.1 > first.1, "caret follows the explicit line");
        // An empty buffer still yields a usable caret.
        let empty = caret("", 0);
        assert!(empty.2 > 0.0);
    }

    #[test]
    fn merge_down_composites_into_the_layer_below_and_undo_restores_it() {
        let mut app = GuazzoApp::blank_app();
        let red = app.doc.add_layer("Red");
        app.doc
            .find_mut(red)
            .unwrap()
            .grid
            .write_rect(5, 5, 1, 1, &[220, 10, 10, 255])
            .unwrap();
        app.active = red;
        app.merge_down();
        assert_eq!(app.doc.layer_count(), 1);
        assert_eq!(
            app.doc.find_mut(app.active).unwrap().grid.pixel(5, 5),
            Some([220, 10, 10, 255])
        );
        assert!(app.history.undo(&mut app.doc));
        assert_eq!(app.doc.layer_count(), 2);
        assert_eq!(
            app.doc.find(app.active).unwrap().grid.pixel(5, 5),
            Some([255, 255, 255, 255])
        );
    }

    #[test]
    fn flatten_image_keeps_the_composite_in_one_layer() {
        let mut app = GuazzoApp::blank_app();
        let red = app.doc.add_layer("Red");
        app.doc
            .find_mut(red)
            .unwrap()
            .grid
            .write_rect(7, 7, 1, 1, &[220, 10, 10, 255])
            .unwrap();
        app.active = red;
        app.flatten_image();
        assert_eq!(app.doc.layer_count(), 1);
        assert_eq!(app.doc.find(app.active).unwrap().name, "Flattened");
        assert_eq!(
            app.doc.find(app.active).unwrap().grid.pixel(7, 7),
            Some([220, 10, 10, 255])
        );
        assert!(app.history.undo(&mut app.doc));
        assert_eq!(app.doc.layer_count(), 2);
    }

    #[test]
    fn tabs_keep_their_documents() {
        let mut app = GuazzoApp::blank_app();
        app.doc.width = 321;
        app.add_tab();
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tab_index, 1);
        assert_eq!(app.doc.width, 1024);
        app.doc.width = 77;
        app.switch_tab(0);
        assert_eq!(app.doc.width, 321);
        app.switch_tab(1);
        assert_eq!(app.doc.width, 77);
        app.close_tab(1);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tab_index, 0);
        assert_eq!(app.doc.width, 321);
    }

    #[test]
    fn tab_switch_preserves_pixels_and_history() {
        let mut app = GuazzoApp::blank_app();
        let id = app.active;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .write_rect(0, 0, 1, 1, &[1, 2, 3, 4])
            .unwrap();
        app.history.push(HistoryEntry {
            label: "Marker".into(),
            bytes: 0,
            undo: Box::new(|_| {}),
            redo: Box::new(|_| {}),
        });
        app.add_tab();
        app.switch_tab(0);
        assert_eq!(app.history.labels(), vec!["Marker"]);
        assert_eq!(
            app.doc.find(id).unwrap().grid.pixel(0, 0),
            Some([1, 2, 3, 4])
        );
    }

    #[test]
    fn tab_switch_keeps_session_annotations() {
        let mut app = GuazzoApp::blank_app();
        app.samples.push([10, 20, 30]);
        app.count_marks.push((4.0, 5.0));
        app.ruler = Some(((0.0, 0.0), (12.0, 8.0)));
        app.notes.push(NotePin {
            x: 7.0,
            y: 9.0,
            text: "remember".into(),
        });
        app.add_tab();
        assert!(app.samples.is_empty());
        app.switch_tab(0);
        assert_eq!(app.samples, vec![[10, 20, 30]]);
        assert_eq!(app.count_marks, vec![(4.0, 5.0)]);
        assert_eq!(app.notes.len(), 1);
        assert_eq!(app.notes[0].text, "remember");
        assert!(app.ruler.is_some());
    }

    #[test]
    fn scatter_dabs_follow_the_count_and_spread() {
        let mut settings = BrushSettings::default();
        settings.scattering.on = true;
        settings.scattering.scatter = 100.0;
        settings.scattering.count = 3.0;
        settings.tip.size = 20.0;
        let base = DabBase {
            x: 50.0,
            y: 50.0,
            radius: 10.0,
            alpha: 1.0,
            color: [10, 20, 30],
            pressure: 1.0,
            tilt: 0.0,
            direction: None,
        };
        let dabs = scattered_dabs(&settings, &base, 7);
        assert_eq!(dabs.len(), 3);
        assert!(dabs.iter().any(|d| (d.x - 50.0).abs() > 0.5));
        assert!(dabs
            .iter()
            .all(|d| (d.x - 50.0).abs() <= 20.0 && (d.y - 50.0).abs() <= 20.0));
    }

    #[test]
    fn quick_mask_hard_brush_protects_and_undo_restores() {
        let mut app = GuazzoApp::blank_app();
        app.brush_size = 6.0;
        app.toggle_quick_mask();
        assert_eq!(app.doc.selection.as_ref().unwrap().alpha_at(40, 40), 255);

        app.color = [20, 20, 20];
        app.begin_quick_mask_stroke();
        app.paint_quick_mask(40.0, 40.0);
        app.finish_quick_mask_stroke();

        assert_eq!(app.doc.selection.as_ref().unwrap().alpha_at(40, 40), 0);
        assert_eq!(app.history.position(), 1);
        app.undo();
        assert_eq!(app.doc.selection.as_ref().unwrap().alpha_at(40, 40), 255);
    }

    #[test]
    fn quick_mask_light_brush_restores_protected_pixels() {
        let mut app = GuazzoApp::blank_app();
        app.brush_size = 5.0;
        app.toggle_quick_mask();
        app.color = [20, 20, 20];
        app.begin_quick_mask_stroke();
        app.paint_quick_mask(40.0, 40.0);
        app.finish_quick_mask_stroke();
        assert_eq!(app.doc.selection.as_ref().unwrap().alpha_at(40, 40), 0);

        app.color = [240, 240, 240];
        app.begin_quick_mask_stroke();
        app.paint_quick_mask(40.0, 40.0);
        app.finish_quick_mask_stroke();
        assert_eq!(app.doc.selection.as_ref().unwrap().alpha_at(40, 40), 255);
    }

    #[test]
    fn thumbnail_downscales_without_upscaling() {
        let mut source = Vec::new();
        for _ in 0..2 {
            for _ in 0..2 {
                source.extend_from_slice(&[255, 0, 0, 255]);
            }
            for _ in 0..2 {
                source.extend_from_slice(&[0, 0, 255, 255]);
            }
        }
        let (thumb, w, h) = thumbnail_rgba(&source, 4, 2, 2, 1).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(&thumb[0..4], &[255, 0, 0, 255]);
        assert_eq!(&thumb[4..8], &[0, 0, 255, 255]);
        let (_, up_w, up_h) = thumbnail_rgba(&source, 4, 2, 100, 100).unwrap();
        assert_eq!((up_w, up_h), (4, 2));
    }

    #[test]
    fn overview_builds_one_card_per_tab() {
        let mut app = GuazzoApp::blank_app();
        app.add_tab();
        let ctx = egui::Context::default();
        app.rebuild_overview(&ctx);
        assert_eq!(app.overview_cards.len(), 2);
        assert!(app.overview_cards.iter().all(|c| c.size.x > 0.0));
        assert!(!app.overview_dirty);
    }

    #[test]
    fn open_kind_recognises_supported_extensions() {
        use std::path::Path;
        assert_eq!(
            open_kind(Path::new("a.guazzo.json")),
            Some(OpenKind::Project)
        );
        assert_eq!(open_kind(Path::new("A.PSD")), Some(OpenKind::Psd));
        assert_eq!(open_kind(Path::new("shot.webp")), Some(OpenKind::Image));
        assert_eq!(open_kind(Path::new("notes.txt")), None);
        assert_eq!(open_kind(Path::new("noext")), None);
    }

    #[test]
    fn closing_the_active_tab_applies_the_neighbour() {
        let mut app = GuazzoApp::blank_app();
        app.doc_name = "A".into();
        app.add_tab();
        app.doc_name = "B".into();
        app.add_tab();
        app.doc_name = "C".into();
        app.switch_tab(0);
        assert_eq!(app.doc_name, "A");
        app.close_tab(0);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tab_index, 0);
        assert_eq!(app.doc_name, "B");
    }

    #[test]
    fn every_adjustment_kind_builds_a_compilable_spec() {
        for kind in AdjustKind::ALL {
            assert_eq!(AdjustKind::from_id(kind.id()), Some(kind));
            let spec = adjustment_spec(&AdjustUi::blank(kind));
            assert_eq!(spec["kind"], kind.id());
            let _ = compile_adjust(&spec);
        }
    }

    #[test]
    fn black_white_spec_follows_the_band_order() {
        let mut ui = AdjustUi::blank(AdjustKind::BlackWhite);
        ui.bw_weights = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let spec = adjustment_spec(&ui);
        let bw = &spec["blackWhite"];
        assert_eq!(bw["r"], 1.0);
        assert_eq!(bw["y"], 2.0);
        assert_eq!(bw["g"], 3.0);
        assert_eq!(bw["c"], 4.0);
        assert_eq!(bw["b"], 5.0);
        assert_eq!(bw["m"], 6.0);
    }

    #[test]
    fn sampler_keeps_the_latest_four_swatches() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Paint");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(8, 8, 1, 1, &[200, 20, 30, 255])
            .unwrap();
        app.add_sample(8.0, 8.0);
        assert_eq!(app.samples.len(), 1);
        assert_eq!(app.samples[0], [200, 20, 30]);
        for i in 0..5 {
            app.add_sample(8.0, 8.0);
            assert!(app.samples.len() <= 4, "swatch {i} overflowed");
        }
    }

    #[test]
    fn count_and_ruler_keep_their_measurements() {
        let mut app = GuazzoApp::blank_app();
        app.count_marks.push((10.0, 10.0));
        app.count_marks.push((20.0, 20.0));
        assert_eq!(app.count_marks.len(), 2);
        app.ruler = Some(((0.0, 0.0), (30.0, 40.0)));
        let text = app.ruler_text().unwrap();
        assert!(text.contains("50.0"), "expected 50 px, got {text}");
        assert!(text.contains("53.1"), "expected angle, got {text}");
    }

    #[test]
    fn notes_open_at_the_clicked_point_and_reuse_a_nearby_pin() {
        let mut app = GuazzoApp::blank_app();
        app.open_note_at(12.0, 14.0, 1.0);
        let first = app.note_open.expect("note opened");
        assert_eq!(app.notes[first].x, 12.0);
        app.note_draft = "remember this".into();
        if let Some(note) = app.notes.get_mut(first) {
            note.text = app.note_draft.clone();
        }
        app.open_note_at(14.0, 15.0, 1.0);
        assert_eq!(app.notes.len(), 1, "nearby click should reuse the pin");
        assert_eq!(app.notes[first].text, "remember this");
        assert_eq!(app.note_open, Some(first));
    }

    #[test]
    fn selection_changes_are_undoable_with_document_edits() {
        let mut app = GuazzoApp::blank_app();
        assert!(app.doc.selection.is_none());
        app.select_all();
        assert!(app.doc.selection.is_some());
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Select All")
        );
        app.deselect();
        assert!(app.doc.selection.is_none());
        app.undo();
        assert!(
            app.doc.selection.is_some(),
            "undo should restore the selection"
        );
        app.undo();
        assert!(
            app.doc.selection.is_none(),
            "second undo should clear it again"
        );
        app.redo();
        assert!(
            app.doc.selection.is_some(),
            "redo should restore the select-all"
        );
        app.redo();
        assert!(app.doc.selection.is_none(), "redo should replay deselect");
    }

    #[test]
    fn select_modify_expands_and_is_undoable() {
        let mut app = GuazzoApp::blank_app();
        let mut mask = SelectionMask::new(app.doc.width, app.doc.height);
        mask.select_rect(10.0, 10.0, 20.0, 20.0);
        app.doc.selection = Some(mask);
        let before = app.doc.selection.as_ref().unwrap().bbox().unwrap();
        app.open_select_modify(SelectModify::Expand);
        app.select_ui.amount = 5.0;
        app.apply_select_modify();
        let after = app.doc.selection.as_ref().unwrap().bbox().unwrap();
        assert!(after.w > before.w);
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Expand Selection")
        );
        app.undo();
        let restored = app.doc.selection.as_ref().unwrap().bbox().unwrap();
        assert_eq!(restored.w, before.w);
    }

    #[test]
    fn colour_range_selects_matching_pixels_and_undo_clears_it() {
        let mut app = GuazzoApp::blank_app();
        app.open_select_modify(SelectModify::ColorRange);
        app.select_ui.colour = [255, 255, 255];
        app.select_ui.tolerance = 5.0;
        app.apply_select_modify();
        let bbox = app.doc.selection.as_ref().unwrap().bbox().unwrap();
        assert_eq!((bbox.w, bbox.h), (app.doc.width, app.doc.height));
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Colour Range")
        );
        app.undo();
        assert!(app.doc.selection.is_none());
    }

    #[test]
    fn new_document_uses_requested_size_and_background() {
        let mut app = GuazzoApp::blank_app();
        app.new_w = 320;
        app.new_h = 240;
        app.new_white = true;
        app.create_new_document();
        assert_eq!((app.doc.width, app.doc.height), (320, 240));
        let layer = app.doc.find(app.active).expect("active layer");
        assert_eq!(layer.name, "Background");
        let px = app.doc.composite().expect("composite");
        assert_eq!(&px[(120 * 320 + 160) * 4..][..4], [255, 255, 255, 255]);
        app.new_w = 96;
        app.new_h = 64;
        app.new_white = false;
        app.create_new_document();
        assert_eq!((app.doc.width, app.doc.height), (96, 64));
        assert_eq!(
            app.doc.find(app.active).expect("active layer").name,
            "Layer 1"
        );
    }

    #[test]
    fn closing_the_last_tab_resets_to_a_blank_document() {
        let mut app = GuazzoApp::blank_app();
        app.doc_name = "Only".into();
        app.doc.width = 5;
        app.close_tab(0);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.doc_name, "Untitled");
        assert_eq!(app.doc.width, 1024);
    }
    #[test]
    fn copy_without_selection_takes_the_whole_canvas() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Copy");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(5, 5, 1, 1, &[12, 34, 56, 255])
            .unwrap();
        assert!(app.copy_pixels(false));
        let clip = app.clipboard.as_ref().expect("clipboard");
        assert_eq!((clip.w, clip.h), (app.doc.width, app.doc.height));
        let i = ((5 * clip.w + 5) * 4) as usize;
        assert_eq!(&clip.data[i..i + 4], &[12, 34, 56, 255]);
    }

    #[test]
    fn paste_crops_the_middle_of_an_oversized_clip() {
        let mut app = GuazzoApp::blank_app();
        app.doc = Document::new(2, 2).unwrap();
        app.active = app.doc.add_layer("Base");
        let mut data = vec![[9u8, 9, 9, 255]; 16]
            .into_iter()
            .flatten()
            .collect::<Vec<u8>>();
        for y in 1..3 {
            for x in 1..3 {
                let i = ((y * 4 + x) * 4) as usize;
                data[i..i + 4].copy_from_slice(&[10, 20, 30, 255]);
            }
        }
        app.clipboard = Some(ClipImage { data, w: 4, h: 4 });
        app.paste_pixels();
        let layer = app.doc.find(app.active).expect("pasted layer");
        assert_eq!(layer.name, "Pasted 4 × 4");
        assert_eq!(layer.grid.pixel(0, 0), Some([10, 20, 30, 255]));
        assert_eq!(layer.grid.pixel(1, 1), Some([10, 20, 30, 255]));
    }

    #[test]
    fn copy_merged_flattens_the_stack() {
        let mut app = GuazzoApp::blank_app();
        app.doc = Document::new(3, 3).unwrap();
        let bottom = app.doc.add_layer("Bottom");
        app.doc
            .find_mut(bottom)
            .unwrap()
            .grid
            .write_rect(0, 0, 3, 3, &[200, 10, 10, 255].repeat(9))
            .unwrap();
        let top = app.doc.add_layer("Top");
        app.doc
            .find_mut(top)
            .unwrap()
            .grid
            .write_rect(1, 1, 1, 1, &[10, 10, 200, 255])
            .unwrap();
        app.active = top;
        assert!(app.copy_pixels(true));
        let clip = app.clipboard.as_ref().expect("clipboard");
        assert_eq!((clip.w, clip.h), (3, 3));
        assert_eq!(&clip.data[0..4], &[200, 10, 10, 255]);
        let i = ((3 + 1) * 4) as usize;
        assert_eq!(&clip.data[i..i + 4], &[10, 10, 200, 255]);
    }

    #[test]
    fn filter_specs_are_complete_and_well_formed() {
        assert_eq!(FILTER_SPECS.len(), 30);
        for spec in FILTER_SPECS {
            assert!(!spec.label.is_empty());
            assert!(!spec.group.is_empty());
            assert!(spec.min <= spec.default, "{} default below min", spec.label);
            assert!(spec.default <= spec.max, "{} default above max", spec.label);
        }
        assert_eq!(FILTER_SPECS[0].label, "Gaussian Blur");
        assert_eq!(FILTER_SPECS[29].label, "Maximum");
    }

    #[test]
    fn solarize_filter_respects_the_selection() {
        let mut grid = guazzo_core::tile::TileGrid::new(4, 1).unwrap();
        grid.write_rect(0, 0, 4, 1, &[200, 100, 50, 255].repeat(4))
            .unwrap();
        let mut mask = SelectionMask::new(4, 1);
        mask.select_rect(0.0, 0.0, 2.0, 1.0);
        run_filter_op(
            &mut grid,
            F2Rect {
                x: 0.0,
                y: 0.0,
                w: 4.0,
                h: 1.0,
            },
            FilterOp::Solarize,
            128.0,
            Some(&mask),
        );
        assert_eq!(grid.pixel(0, 0), Some([55, 100, 50, 255]));
        assert_eq!(grid.pixel(1, 0), Some([55, 100, 50, 255]));
        assert_eq!(grid.pixel(2, 0), Some([200, 100, 50, 255]));
        assert_eq!(grid.pixel(3, 0), Some([200, 100, 50, 255]));
    }

    #[test]
    fn autosave_path_prefers_the_override_and_otherwise_uses_the_platform_base() {
        let base = PathBuf::from("/tmp/guazzo-platform");
        assert_eq!(
            autosave_path_from(Some(PathBuf::from("/tmp/guazzo-override")), base.clone()),
            PathBuf::from("/tmp/guazzo-override").join("autosave-v2.bin")
        );
        assert_eq!(
            autosave_path_from(None, base.clone()),
            base.join("autosave-v2.bin")
        );
    }

    #[test]
    fn adjustment_layer_previews_without_history_and_cancel_restores() {
        let mut app = GuazzoApp::blank_app();
        app.add_adjustment_layer("brightness-contrast");
        let id = app.active;
        let before_edits = app.history.labels().len();

        app.adjust.brightness = -60.0;
        app.preview_adjustment_layer();
        let preview = app.doc.find(id).unwrap().adjust.clone().unwrap();
        assert_eq!(preview["brightness"].as_f64(), Some(-60.0));
        assert_eq!(app.history.labels().len(), before_edits);

        app.apply_adjustment();
        assert_eq!(app.history.labels().len(), before_edits + 1);
        app.history.undo(&mut app.doc);
        let undone = app.doc.find(id).unwrap().adjust.clone().unwrap();
        assert_eq!(undone["brightness"].as_f64().unwrap_or(0.0), 0.0);

        app.adjust.brightness = -20.0;
        app.preview_adjustment_layer();
        app.cancel_adjust_preview();
        let cancelled = app.doc.find(id).unwrap().adjust.clone().unwrap();
        assert_eq!(cancelled["brightness"].as_f64().unwrap_or(0.0), 0.0);
    }

    #[test]
    fn smart_object_conversion_and_rasterization_are_undoable() {
        let mut app = GuazzoApp::blank_app();
        let id = app.active;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .write_rect(8, 8, 2, 2, &[200, 40, 40, 255].repeat(4))
            .unwrap();

        app.convert_to_smart_object();
        assert!(app.doc.find(id).unwrap().smart.is_some());
        app.history.undo(&mut app.doc);
        assert!(app.doc.find(id).unwrap().smart.is_none());
        app.history.redo(&mut app.doc);
        assert!(app.doc.find(id).unwrap().smart.is_some());

        app.rasterize_smart_object();
        assert!(app.doc.find(id).unwrap().smart.is_none());
        app.history.undo(&mut app.doc);
        assert!(app.doc.find(id).unwrap().smart.is_some());
    }

    #[test]
    fn rasterize_type_clears_the_recipe_and_undo_restores_it() {
        let mut app = GuazzoApp::blank_app();
        let id = app.active;
        app.doc.find_mut(id).unwrap().text_data = Some(serde_json::json!({"lines": []}));
        app.rasterize_type();
        assert!(app.doc.find(id).unwrap().text_data.is_none());
        app.history.undo(&mut app.doc);
        assert!(app.doc.find(id).unwrap().text_data.is_some());
    }

    #[test]
    fn layer_property_edits_are_undoable() {
        let mut app = GuazzoApp::blank_app();
        let id = app.active;

        app.set_layer_visible(id, false);
        assert!(!app.doc.find(id).unwrap().visible);
        app.history.undo(&mut app.doc);
        assert!(app.doc.find(id).unwrap().visible);

        app.set_layer_locked(id, true);
        assert!(app.doc.find(id).unwrap().locked);
        app.history.undo(&mut app.doc);
        assert!(!app.doc.find(id).unwrap().locked);

        app.set_layer_blend(id, "multiply".into());
        assert_eq!(app.doc.find(id).unwrap().blend_mode, "multiply");
        app.history.undo(&mut app.doc);
        assert_eq!(app.doc.find(id).unwrap().blend_mode, "normal");

        app.layer_prop_before = Some(app.doc.clone());
        app.layer_prop_dirty = true;
        app.doc.find_mut(id).unwrap().opacity = 0.5;
        app.commit_layer_property("Layer Opacity 50%");
        assert_eq!(app.doc.find(id).unwrap().opacity, 0.5);
        app.history.undo(&mut app.doc);
        assert_eq!(app.doc.find(id).unwrap().opacity, 1.0);
    }

    #[test]
    fn drag_into_group_moves_layer_and_undo_restores_parent() {
        let mut app = GuazzoApp::blank_app();
        let background = app.active;
        let group = app.doc.add_group("Target");
        app.drag_layer = Some(background);
        app.drag_hover = Some(group);
        app.finish_layer_drag();
        assert_eq!(app.doc.parent_of(background), Some(Some(group)));
        assert!(app.history.can_undo());
        app.history.undo(&mut app.doc);
        assert_eq!(app.doc.parent_of(background), Some(None));
    }

    #[test]
    fn apply_style_range_restyles_a_character_span() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Rich");
        app.doc.find_mut(id).expect("layer").text_data = Some(serde_json::json!({
            "size": 24.0,
            "color": [10, 10, 10],
            "lines": [[{"text": "hello world", "font": "Arial"}]],
            "x": 0.0, "y": 0.0, "w": 300.0, "h": 40.0, "align": "left"
        }));
        app.active = id;
        app.open_text_runs();
        app.runs.restyle_line = 0;
        app.runs.restyle_from = 6;
        app.runs.restyle_to = 11;
        app.runs.restyle_bold = true;
        app.apply_style_range();
        let lines = app
            .doc
            .find(id)
            .and_then(|l| l.text_data.as_ref())
            .and_then(|m| m.get("lines"))
            .and_then(|v| v.as_array())
            .cloned()
            .expect("recipe lines");
        let segs = lines[0].as_array().expect("first line");
        let bold: String = segs
            .iter()
            .filter(|s| s.get("bold").and_then(|v| v.as_bool()) == Some(true))
            .map(|s| s.get("text").and_then(|v| v.as_str()).unwrap_or(""))
            .collect();
        let plain: String = segs
            .iter()
            .filter(|s| s.get("bold").and_then(|v| v.as_bool()) != Some(true))
            .map(|s| s.get("text").and_then(|v| v.as_str()).unwrap_or(""))
            .collect();
        assert_eq!(bold, "world");
        assert_eq!(plain, "hello ");
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Edit Text Runs")
        );
    }

    #[test]
    fn transform_scale_rotate_commit_is_one_undo_entry() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Transform");
        app.active = id;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(100, 100, 24, 24, [220, 40, 40, 255]);
        let before_grid = grid_pixels(&app.doc.find(id).unwrap().grid);
        let before_entries = app.history.labels().len();

        app.tool = Tool::Transform;
        app.begin_transform();
        assert!(app.transform_box.is_some());
        app.transform_spec.scale_x = 2.0;
        app.transform_spec.scale_y = 2.0;
        app.transform_spec.angle_deg = 30.0;
        app.commit_transform();

        assert_eq!(app.history.labels().len(), before_entries + 1);
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Full Transform")
        );
        assert_ne!(grid_pixels(&app.doc.find(id).unwrap().grid), before_grid);
        assert!(app.transform_box.is_none());
        assert!(app.transform_before.is_none());

        app.history.undo(&mut app.doc);
        assert_eq!(grid_pixels(&app.doc.find(id).unwrap().grid), before_grid);
    }

    #[test]
    fn transform_cancel_restores_pixels_selection_and_history() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Transform");
        app.active = id;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(60, 60, 16, 16, [40, 200, 40, 255]);
        let mut selection = SelectionMask::new(app.doc.width, app.doc.height);
        selection.select_rect(60.0, 60.0, 16.0, 16.0);
        app.doc.selection = Some(selection.clone());
        let before_grid = grid_pixels(&app.doc.find(id).unwrap().grid);
        let before_entries = app.history.labels().len();

        app.tool = Tool::Transform;
        app.begin_transform();
        app.transform_spec.dx = 90.0;
        app.transform_spec.scale_x = 1.8;
        app.cancel_transform();

        assert_eq!(grid_pixels(&app.doc.find(id).unwrap().grid), before_grid);
        assert!(app
            .doc
            .selection
            .as_ref()
            .is_some_and(|s| s.identical(&selection)));
        assert_eq!(app.history.labels().len(), before_entries);
        assert!(app.transform_box.is_none());
        assert!(app.transform_before.is_none());
        assert!(app.transform_preview_tex.is_none());
    }

    #[test]
    fn transform_selection_gating_moves_only_selected_pixels() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Transform");
        app.active = id;
        {
            let grid = &mut app.doc.find_mut(id).unwrap().grid;
            grid.fill_rect(50, 50, 12, 12, [255, 0, 0, 255]);
            grid.fill_rect(200, 200, 12, 12, [0, 0, 255, 255]);
        }
        let mut selection = SelectionMask::new(app.doc.width, app.doc.height);
        selection.select_rect(50.0, 50.0, 12.0, 12.0);
        let old_bb = selection.bbox().unwrap();
        app.doc.selection = Some(selection);
        let blue_before = app.doc.find(id).unwrap().grid.pixel(200, 200).unwrap();

        app.tool = Tool::Transform;
        app.begin_transform();
        app.transform_spec.dx = 40.0;
        app.commit_transform();

        let layer = app.doc.find(id).unwrap();
        assert_eq!(layer.grid.pixel(200, 200).unwrap(), blue_before);
        let new_bb = app.doc.selection.as_ref().unwrap().bbox().unwrap();
        assert!(
            new_bb.x >= old_bb.x + 30,
            "selection should follow the moved pixels"
        );
        let moved = layer.grid.pixel(old_bb.x + 40, old_bb.y + 2).unwrap();
        assert!(
            moved[3] > 0 && moved[0] > moved[2],
            "red pixels should move: {moved:?}"
        );
    }

    #[test]
    fn transform_reference_point_and_keep_aspect_drive_spec() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Transform");
        app.active = id;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(80, 80, 20, 20, [10, 10, 200, 255]);
        app.tool = Tool::Transform;
        app.transform_ref = [0.0, 0.0];
        app.begin_transform();
        assert_eq!(app.transform_spec.reference, [0.0, 0.0]);

        let box_ = [0.0, 0.0, 100.0, 100.0];
        let spec = app.transform_spec.clone();
        let (free_x, free_y) = GuazzoApp::transform_scale_for_drag(
            box_,
            &spec,
            TransformHandle::CornerBR,
            (100.0, 100.0),
            (150.0, 100.0),
            false,
        );
        assert!((free_x - 1.5).abs() < 1e-9);
        assert!((free_y - 1.0).abs() < 1e-9);
        let (locked_x, locked_y) = GuazzoApp::transform_scale_for_drag(
            box_,
            &spec,
            TransformHandle::CornerBR,
            (100.0, 100.0),
            (150.0, 100.0),
            true,
        );
        assert_eq!(locked_x, locked_y);
        assert!((locked_x - 1.5).abs() < 1e-9);

        // Dragging the reference locator updates both the spec and the UI setting.
        app.transform_handle = Some(TransformHandle::Reference);
        app.transform_drag_start = Some((50.0, 50.0));
        app.transform_pointer_move(100.0, 85.0);
        assert_eq!(app.transform_spec.reference, [1.0, 0.25]);
        assert_eq!(app.transform_ref, [1.0, 0.25]);
    }

    #[test]
    fn transform_smart_placement_leaves_source_pixels_unchanged() {
        let mut app = GuazzoApp::blank_app();
        let id = app.active;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(8, 8, 4, 4, [210, 30, 30, 255]);
        app.convert_to_smart_object();
        let source_before = app.doc.find(id).unwrap().smart.clone().unwrap();
        let footprint = content_bounds(&app.doc.find(id).unwrap().grid)
            .or_else(|| guazzo_core::transform::grid_bbox(&app.doc.find(id).unwrap().grid))
            .unwrap();
        let grid_before = grid_pixels(&app.doc.find(id).unwrap().grid);

        app.tool = Tool::Transform;
        app.begin_transform();
        app.transform_spec.dx = 15.0;
        app.transform_spec.dy = 5.0;
        app.commit_transform();

        let layer = app.doc.find(id).unwrap();
        let source_after = layer.smart.as_ref().unwrap();
        assert_eq!(source_after.width, source_before.width);
        assert_eq!(source_after.height, source_before.height);
        assert_eq!(source_after.data, source_before.data);
        let placement = layer.smart_placement.expect("placement recorded");
        assert!((placement.matrix[0][2] - (footprint.x as f64 + 15.0)).abs() < 1e-6);
        assert!((placement.matrix[1][2] - (footprint.y as f64 + 5.0)).abs() < 1e-6);
        assert_ne!(grid_pixels(&layer.grid), grid_before);
    }

    #[test]
    fn transform_handle_hit_test_and_warp_grid_offsets() {
        let box_ = [0.0, 0.0, 100.0, 100.0];
        let spec = FullTransformSpec::default();
        assert_eq!(
            GuazzoApp::transform_handle_at(box_, &spec, (1.0, 1.0), 6.0, 30.0),
            Some(TransformHandle::CornerTL)
        );
        assert_eq!(
            GuazzoApp::transform_handle_at(box_, &spec, (100.0, 50.0), 6.0, 30.0),
            Some(TransformHandle::EdgeRight)
        );
        assert_eq!(
            GuazzoApp::transform_handle_at(box_, &spec, (50.0, -30.0), 6.0, 30.0),
            Some(TransformHandle::Rotate)
        );
        assert_eq!(
            GuazzoApp::transform_handle_at(box_, &spec, (50.0, 50.0), 6.0, 30.0),
            Some(TransformHandle::Reference)
        );

        let bulge = GuazzoApp::warp_preset_offsets(3, WarpPreset::Bulge);
        assert_eq!(bulge.len(), 9);
        assert_eq!(bulge[4], [0.0, 0.0]);
        assert!(bulge[0][0] < 0.0 && bulge[0][1] < 0.0);
        assert_eq!(
            GuazzoApp::warp_preset_offsets(4, WarpPreset::Wave).len(),
            16
        );

        let mut warp_spec = FullTransformSpec::default();
        warp_spec.warp.enabled = true;
        warp_spec.warp.grid = 4;
        warp_spec.warp.offsets = vec![[0.0, 0.0]; 16];
        warp_spec.warp.offsets[5] = [10.0, -5.0];
        let target = [(100.0 / 3.0) + 10.0, (100.0 / 3.0) - 5.0];
        assert_eq!(
            GuazzoApp::transform_handle_at(
                box_,
                &warp_spec,
                (target[0] as f32, target[1] as f32),
                6.0,
                30.0
            ),
            Some(TransformHandle::WarpPoint(5))
        );
    }

    #[test]
    fn mask_from_selection_reveals_selected_and_hides_outside() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Masked");
        app.active = id;

        // No selection must not leave an empty mask attached.
        app.add_layer_mask(true);
        assert!(
            app.doc.find(id).unwrap().mask.is_none(),
            "from-selection must refuse a mask without a selection"
        );

        let mut selection = SelectionMask::new(app.doc.width, app.doc.height);
        selection.select_rect(20.0, 20.0, 10.0, 10.0);
        app.doc.selection = Some(selection);
        app.add_layer_mask(true);

        let layer = app.doc.find(id).unwrap();
        let mask = layer.mask.as_ref().expect("mask from selection");
        assert_eq!(
            guazzo_core::document::mask_at(Some(mask), 25, 25, 0),
            255,
            "selected pixels should be revealed"
        );
        assert_eq!(
            guazzo_core::document::mask_at(Some(mask), 200, 200, 0),
            0,
            "pixels outside the selection should be hidden"
        );
    }

    #[test]
    fn apply_layer_mask_bakes_alpha_and_clears_mask() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Bake");
        app.active = id;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(10, 10, 4, 4, [200, 100, 50, 255]);
        app.add_layer_mask(false);
        app.doc
            .find_mut(id)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .fill_rect(10, 10, 2, 4, [255, 255, 255, 255]);

        app.apply_layer_mask();

        let layer = app.doc.find(id).unwrap();
        assert!(layer.mask.is_none(), "baking removes the mask");
        let hidden = layer.grid.pixel(10, 10).unwrap();
        assert_eq!(hidden[3], 0, "masked pixels lose alpha");
        assert_eq!(&hidden[..3], &[200u8, 100, 50], "colour is unchanged");
        assert_eq!(
            layer.grid.pixel(12, 10).unwrap()[3],
            255,
            "unmasked pixels stay opaque"
        );
    }

    #[test]
    fn apply_layer_mask_is_one_undo_entry() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Undoable bake");
        app.active = id;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(20, 20, 2, 2, [10, 20, 30, 255]);
        app.add_layer_mask(false);
        app.doc
            .find_mut(id)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .fill_rect(20, 20, 2, 2, [255, 255, 255, 255]);
        let entries = app.history.labels().len();

        app.apply_layer_mask();

        assert_eq!(app.history.labels().len(), entries + 1);
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Apply Layer Mask")
        );
        assert_eq!(app.doc.find(id).unwrap().grid.pixel(20, 20).unwrap()[3], 0);

        app.undo();
        let layer = app.doc.find(id).unwrap();
        assert!(layer.mask.is_some(), "undo restores the mask");
        assert_eq!(
            layer.grid.pixel(20, 20).unwrap()[3],
            255,
            "undo restores the alpha"
        );

        app.redo();
        let layer = app.doc.find(id).unwrap();
        assert!(layer.mask.is_none(), "redo re-applies the mask");
        assert_eq!(layer.grid.pixel(20, 20).unwrap()[3], 0);
    }

    #[test]
    fn delete_layer_mask_removes_mask_and_restores_full_opacity() {
        let mut app = GuazzoApp::blank_app();
        let id = app.doc.add_layer("Delete mask");
        app.active = id;
        app.doc
            .find_mut(id)
            .unwrap()
            .grid
            .fill_rect(30, 30, 2, 2, [40, 200, 60, 255]);
        let original = app.doc.find(id).unwrap().grid.pixel(30, 30).unwrap();
        app.add_layer_mask(false);
        app.doc
            .find_mut(id)
            .unwrap()
            .mask
            .as_mut()
            .unwrap()
            .fill_rect(30, 30, 2, 2, [255, 255, 255, 255]);
        let masked = app.doc.find(id).unwrap().mask.as_ref().unwrap();
        assert_eq!(
            guazzo_core::document::mask_at(Some(masked), 30, 30, 255),
            0,
            "a painted mask should hide the pixels"
        );

        app.delete_layer_mask();

        let layer = app.doc.find(id).unwrap();
        assert!(layer.mask.is_none());
        assert_eq!(
            guazzo_core::document::mask_at(layer.mask.as_ref(), 30, 30, 255),
            255,
            "without a mask the pixels are fully opaque"
        );
        assert_eq!(
            layer.grid.pixel(30, 30).unwrap(),
            original,
            "deleting a mask must not bake pixels"
        );
    }

    #[test]
    fn selection_brush_add_paints_only_the_dab_region() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Paint");
        app.active = layer;
        app.doc
            .find_mut(layer)
            .unwrap()
            .grid
            .write_rect(40, 40, 1, 1, &[200, 10, 20, 255])
            .unwrap();
        app.tool = Tool::SelectionBrush;
        app.brush_size = 4.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;
        app.begin_selection_brush(40.0, 40.0, false);
        app.finish_selection_brush();

        let selection = app.doc.selection.as_ref().expect("selection created");
        assert_eq!(selection.alpha_at(40, 40), 255, "dab centre selected");
        assert_eq!(
            selection.alpha_at(43, 40),
            255,
            "inside the radius selected"
        );
        assert_eq!(
            selection.alpha_at(46, 40),
            0,
            "outside the radius untouched"
        );
        assert_eq!(selection.alpha_at(0, 0), 0);
        assert_eq!(
            app.doc.find(layer).unwrap().grid.pixel(40, 40),
            Some([200, 10, 20, 255]),
            "Selection Brush must never paint layer pixels"
        );
    }

    #[test]
    fn selection_brush_subtract_removes_the_painted_region() {
        let mut app = GuazzoApp::blank_app();
        let mut mask = SelectionMask::new(app.doc.width, app.doc.height);
        mask.select_rect(30.0, 30.0, 30.0, 30.0);
        app.doc.selection = Some(mask);
        app.tool = Tool::SelectionBrush;
        app.brush_size = 4.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;

        app.begin_selection_brush(40.0, 40.0, true);
        app.finish_selection_brush();

        let selection = app.doc.selection.as_ref().expect("selection kept");
        assert_eq!(selection.alpha_at(40, 40), 0, "dab region deselected");
        assert_eq!(
            selection.alpha_at(50, 50),
            255,
            "pixels outside the dab stay selected"
        );
    }

    #[test]
    fn selection_brush_hardness_limits_feathered_alpha() {
        let mut app = GuazzoApp::blank_app();
        app.tool = Tool::SelectionBrush;
        app.brush_size = 10.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;
        app.brush_hardness = 30.0;

        app.begin_selection_brush(50.0, 50.0, false);
        app.finish_selection_brush();
        let soft = app.doc.selection.as_ref().unwrap().alpha_at(58, 50);
        assert!(
            soft > 0 && soft < 255,
            "feathered edge should be partial alpha, got {soft}"
        );

        app.brush_hardness = 100.0;
        app.begin_selection_brush(50.0, 50.0, false);
        app.finish_selection_brush();
        let hard = app.doc.selection.as_ref().unwrap().alpha_at(58, 50);
        assert_eq!(hard, 255, "hard brush should fill the same spot solidly");
    }

    #[test]
    fn selection_brush_stroke_is_one_undo_entry() {
        let mut app = GuazzoApp::blank_app();
        app.tool = Tool::SelectionBrush;
        app.brush_size = 3.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;
        let before = app.history.labels().len();

        app.begin_selection_brush(20.0, 20.0, false);
        for x in 24..40 {
            app.paint_selection_brush_dab(x as f32, 20.0);
        }
        app.finish_selection_brush();

        assert_eq!(
            app.history.labels().len(),
            before + 1,
            "one entry for the stroke"
        );
        assert_eq!(
            app.history.labels().last().map(String::as_str),
            Some("Selection Brush")
        );
        app.undo();
        assert!(
            app.doc.selection.is_none(),
            "one undo removes the entire stroke"
        );
    }

    fn paint_alpha(app: &GuazzoApp, layer: LayerId, x: i64, y: i64) -> u8 {
        app.doc
            .find(layer)
            .unwrap()
            .grid
            .pixel(x, y)
            .unwrap_or([0, 0, 0, 0])[3]
    }

    #[test]
    fn resolved_settings_mirror_the_bar() {
        let mut app = GuazzoApp::blank_app();
        app.brush_size = 13.0;
        app.brush_hardness = 42.0;
        app.brush_scatter = 7.0;
        app.brush_count = 4.0;
        app.brush_smooth = 33.0;
        app.brush_dual_tip = DualTipKind::Spray;
        app.brush_dual_scale = 66.0;
        app.brush_settings.tip.spacing = 40.0;

        let settings = app.resolved_brush_settings();
        assert_eq!(settings.tip.size, 26.0, "bar size is a radius");
        assert_eq!(settings.tip.hardness, 42.0);
        assert_eq!(settings.scattering.scatter, 7.0);
        assert_eq!(settings.scattering.count, 4.0);
        assert!(settings.scattering.on, "scatter above zero switches it on");
        assert_eq!(settings.smoothing, 33.0);
        assert_eq!(settings.dual.scale, 66.0);
        assert!(settings.dual.on);
        assert_eq!(settings.tip.spacing, 40.0, "panel spacing survives");
    }

    #[test]
    fn brush_settings_texture_and_noise_reach_the_stroke() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Paint");
        app.active = layer;
        app.tool = Tool::Brush;
        app.brush_size = 10.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;

        app.brush_settings.texture.on = true;
        app.brush_settings.texture.depth = 100.0;
        app.paint(30.0, 30.0, None);
        let textured: Vec<u8> = (24..36)
            .flat_map(|y| (24..36).map(move |x| (x, y)))
            .map(|(x, y)| paint_alpha(&app, layer, x, y))
            .collect();
        assert!(
            textured.iter().any(|a| *a < 255),
            "grain must modulate the dab, got {textured:?}"
        );
        assert!(textured.iter().any(|a| *a > 0), "grain keeps some coverage");

        app.brush_settings.texture.on = false;
        app.brush_settings.noise = 100.0;
        app.paint(60.0, 30.0, None);
        let noisy: Vec<u8> = (24..36)
            .flat_map(|y| (54..66).map(move |x| (x, y)))
            .map(|(x, y)| paint_alpha(&app, layer, x, y))
            .collect();
        assert!(
            noisy.iter().any(|a| *a < 255 && *a > 0),
            "noise must vary dab alpha, got {noisy:?}"
        );
    }

    #[test]
    fn brush_shape_angle_reaches_stamp_dab() {
        let mut app = GuazzoApp::blank_app();
        let layer = app.doc.add_layer("Paint");
        app.active = layer;
        app.tool = Tool::Brush;
        app.brush_tip = BrushTipKind::Round;
        app.brush_size = 10.0;
        app.brush_hardness = 100.0;
        app.brush_opacity = 100.0;
        app.brush_flow = 100.0;
        app.brush_settings.tip.angle = 90.0;
        app.brush_settings.tip.roundness = 30.0;

        app.paint(50.0, 50.0, None);
        assert_eq!(
            paint_alpha(&app, layer, 50, 54),
            255,
            "major axis follows the 90 degree angle"
        );
        assert_eq!(
            paint_alpha(&app, layer, 54, 50),
            0,
            "minor axis is flattened at 90 degrees"
        );
    }
    #[test]
    fn panel_order_defaults_and_move_reorders_dock() {
        let mut order = default_panel_order();
        assert_eq!(
            order,
            vec![
                PanelKind::Layers,
                PanelKind::History,
                PanelKind::Histogram,
                PanelKind::Info,
                PanelKind::Adjustments,
                PanelKind::Tonal,
                PanelKind::Filters,
                PanelKind::Colour,
                PanelKind::Brush,
            ]
        );
        assert!(PanelKind::Layers.default_open());
        assert!(!PanelKind::Brush.default_open());

        // Brush above Histogram, straight from the request.
        let histogram = order
            .iter()
            .position(|k| *k == PanelKind::Histogram)
            .unwrap();
        assert!(move_panel_to(&mut order, PanelKind::Brush, histogram));
        assert_eq!(
            &order[..4],
            &[
                PanelKind::Layers,
                PanelKind::History,
                PanelKind::Brush,
                PanelKind::Histogram
            ]
        );

        // Info below Tonal: the slot is an index in the list without Info.
        let others: Vec<PanelKind> = order
            .iter()
            .copied()
            .filter(|k| *k != PanelKind::Info)
            .collect();
        let tonal = others.iter().position(|k| *k == PanelKind::Tonal).unwrap();
        assert!(move_panel_to(&mut order, PanelKind::Info, tonal + 1));
        let tonal = order.iter().position(|k| *k == PanelKind::Tonal).unwrap();
        assert_eq!(order[tonal + 1], PanelKind::Info);
        assert_eq!(order.len(), 9, "reordering never loses a panel");

        // Out-of-range slots clamp instead of panicking.
        assert!(move_panel_to(&mut order, PanelKind::Layers, 99));
        assert_eq!(order.last(), Some(&PanelKind::Layers));
    }

    #[test]
    fn brush_settings_popup_toggles_and_closes_via_open_flag() {
        let mut app = GuazzoApp::blank_app();
        assert!(!app.brush_settings_open);
        assert!(
            app.dock_brush_shows_controls(),
            "the dock owns the controls"
        );

        app.brush_settings_open = true;
        assert!(
            !app.dock_brush_shows_controls(),
            "the popup suppresses the dock copy"
        );

        app.apply_brush_settings_open(false);
        assert!(
            !app.brush_settings_open,
            "the window X writes the flag back"
        );
        assert!(
            app.dock_brush_shows_controls(),
            "the dock takes the controls back"
        );
    }

    #[test]
    fn brush_preview_key_changes_with_size_and_tip() {
        let mut app = GuazzoApp::blank_app();
        let base = app.brush_preview_key();
        assert_eq!(app.brush_preview_key(), base, "stable when nothing changes");

        app.brush_size = 17.0;
        let sized = app.brush_preview_key();
        assert_ne!(sized, base, "size feeds the preview");
        assert_eq!(sized.0.tip.size, 34.0, "bar size is a radius");

        app.brush_tip = BrushTipKind::Chalk;
        let tipped = app.brush_preview_key();
        assert_ne!(tipped, sized, "tip shape feeds the preview");
        assert_eq!(tipped.1, BrushTipKind::Chalk);

        app.brush_dual_tip = DualTipKind::Spray;
        assert_ne!(app.brush_preview_key().2, tipped.2);
    }
}
