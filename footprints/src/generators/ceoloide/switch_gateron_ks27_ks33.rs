//! `ceoloide/switch_gateron_ks27_ks33`
//!
//! Ported from `switch_gateron_ks27_ks33.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Authors: @nxtk
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::error::GeneratorError;
use crate::generators::switch_shared::{emit_keycap_rect, outer_pad_rratio};
use crate::generators::util::emit_courtyard_rect;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, KeycapParameters, License};
use crate::sexpr_writer::{Drill, SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "S"), bool("reversible", false), bool("solder", true), bool("hotswap", true),
    num("keycap_width", 18.0), num("keycap_height", 18.0), bool("include_corner_marks", false),
    bool("include_centerhole_net", false), bool("include_keycap", true), bool("include_stem_outline", false),
    bool("include_led_outline", false), bool("include_socket_silks", false), bool("include_socket_fabs", false),
    bool("include_custom_solder_pads", false), bool("allow_soldermask_bridges", true),
    num("outer_pad_width_front", 2.6), num("outer_pad_width_back", 2.6),
    str("switch_3dmodel_filename", "${KIPRJMOD}/models/boardstudio/gdek/KS33.stp"), num("pcb_thickness", 1.6),
    arr("switch_3dmodel_xyz_offset", "[]"), arr("switch_3dmodel_xyz_rotation", "[]"), arr("switch_3dmodel_xyz_scale", "[1,1,1]"),
    model_c("hotswap", "", "[0,0,0]", "[0,0,0]", "[1,1,1]"),
    model_c("keycap", "", "[0,0,0]", "[0,0,0]", "[1,1,1]"),
    nets["from", "to"], net("CENTERHOLE", "GND"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/switch_gateron_ks27_ks33",
    display_name: "switch gateron ks27 ks33",
    kind: PartKind::Switch,
    matrix_terminals: Some(("from", "to")),
    keycap_parameters: Some(KeycapParameters {
        width: "keycap_width",
        height: "keycap_height",
    }),
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@nxtk",
    },
    body: crate::registry::Body::Text(body),
};

const CORNER_MARKS_KS: &str =
    "-7 -6 -7 -7; -7 7 -7 6; -7 7 -6 7; -6 -7 -7 -7; 6 7 7 7; 7 -7 6 -7; 7 -7 7 -6; 7 6 7 7";
const STEM_LEFT: &str = "PS -0.525791 -3.207186 -0.869467 -3.131537 -1.202949 -3.019174 -1.522327 -2.871414 -1.823858 -2.689989 -2.104005 -2.477027 -2.359485 -2.235023 -2.389234 -2.2 -4.7 -2.2 -4.7 2.2 -2.389234 2.2 -2.359485 2.235023 -2.104005 2.477027 -1.823858 2.689989 -1.522327 2.871414 -1.202949 3.019174 -0.869467 3.131537 -0.525791 3.207186 -0.175951 3.245234 0 3.245234 0 2.845178 -0.165713 2.845178 -0.494897 2.806702 -0.817389 2.73027 -1.128827 2.616916 -1.425 2.468172 -1.701902 2.286051 -1.955789 2.073015 -2.183227 1.831945 -2.38114 1.566101 -2.546853 1.279078 -2.678124 0.974757 -2.773178 0.657255 -2.830729 0.330865 -2.85 0 -2.830729 -0.330865 -2.773178 -0.657255 -2.678124 -0.974757 -2.546853 -1.279078 -2.38114 -1.566101 -2.183227 -1.831945 -1.955789 -2.073015 -1.701902 -2.286051 -1.425 -2.468172 -1.128827 -2.616916 -0.817389 -2.73027 -0.494897 -2.806702 -0.165713 -2.845178 0 -2.845178 0 -3.245234 -0.175951 -3.245234";
const STEM_CROSS: &str = "PS -0.55 -0.55 -0.55 -2 0.55 -2 0.55 -0.55 2 -0.55 2 0.55 0.55 0.55 0.55 2 -0.55 2 -0.55 0.55 -2 0.55 -2 -0.55";
const FAB_F: &str = "-6.65 6.525 -6.65 4.975; -6.55 4.875 -5.025 4.875; -5.025 4.875 -5.025 3.675; -5.025 4.875 -5.025 6.625; -5.025 6.625 -6.55 6.625; -5.025 6.625 -5.025 7.825; -4.925 3.575 0.788397 3.575; -4.925 7.925 -0.775 7.925; -0.675 7.825 -0.675 7.325; -0.475 7.125 0.625 7.125; 0.825 7.325 0.825 7.825; 0.925 7.925 1.022371 7.925; 2.642949 2.658975 1.288397 3.441026; 2.742949 7.008975 1.272371 7.858013; 6.725 2.525 3.142949 2.525; 6.725 6.875 3.242949 6.875; 6.825 3.825 6.825 2.625; 6.825 3.825 8.35 3.825; 6.825 5.575 6.825 3.825; 6.825 6.775 6.825 5.575; 8.35 5.575 6.825 5.575; 8.45 3.925 8.45 5.475; A -6.65 4.975 -6.620711 4.904289 -6.55 4.875; A -6.55 6.625 -6.620711 6.595711 -6.65 6.525; A -5.025 3.675 -4.995711 3.604289 -4.925 3.575; A -4.925 7.925 -4.995711 7.895711 -5.025 7.825; A -0.675 7.325 -0.616421 7.183579 -0.475 7.125; A -0.675 7.825 -0.704289 7.895711 -0.775 7.925; A 0.625 7.125 0.76642 7.183579 0.825 7.325; A 0.925 7.925 0.854288 7.895711 0.825 7.825; A 1.272371 7.858013 1.151778 7.907947 1.022371 7.925; A 1.288397 3.441026 1.047216 3.540926 0.788397 3.575; A 2.642949 2.658975 2.884134 2.559088 3.142949 2.525; A 2.742949 7.008975 2.984134 6.909088 3.242949 6.875; A 6.725 2.525 6.795709 2.55429 6.825 2.625; A 6.825 6.775 6.795711 6.845711 6.725 6.875; A 8.35 3.825 8.420709 3.85429 8.45 3.925; A 8.45 5.475 8.420711 5.545711 8.35 5.575; CN -2.6 5.75 -1.1 5.75; CN 4.4 4.7 5.9 4.7";
const FAB_B: &str = "-8.45 5.475 -8.45 3.925; -8.35 3.825 -6.825 3.825; -6.825 2.625 -6.825 3.825; -6.825 3.825 -6.825 5.575; -6.825 5.575 -8.35 5.575; -6.825 5.575 -6.825 6.775; -3.242949 6.875 -6.725 6.875; -3.142949 2.525 -6.725 2.525; -1.288397 3.441026 -2.642949 2.658975; -1.272371 7.858013 -2.742949 7.008975; -1.022371 7.925 -0.925 7.925; -0.825 7.825 -0.825 7.325; -0.788397 3.575 4.925 3.575; -0.625 7.125 0.475 7.125; 0.675 7.325 0.675 7.825; 0.775 7.925 4.925 7.925; 5.025 3.675 5.025 4.875; 5.025 4.875 6.55 4.875; 5.025 6.625 5.025 4.875; 5.025 7.825 5.025 6.625; 6.55 6.625 5.025 6.625; 6.65 4.975 6.65 6.525; A -8.45 3.925 -8.420711 3.854289 -8.35 3.825; A -8.35 5.575 -8.420711 5.545711 -8.45 5.475; A -6.825 2.625 -6.795711 2.554289 -6.725 2.525; A -6.725 6.875 -6.795711 6.845711 -6.825 6.775; A -3.242949 6.875 -2.98413 6.909077 -2.742949 7.008975; A -3.142949 2.525 -2.88413 2.559077 -2.642949 2.658975; A -1.022371 7.925 -1.15178 7.907962 -1.272371 7.858013; A -0.825 7.325 -0.766421 7.183579 -0.625 7.125; A -0.825 7.825 -0.854289 7.895711 -0.925 7.925; A -0.788397 3.575 -1.047216 3.540927 -1.288397 3.441026; A 0.475 7.125 0.616421 7.183579 0.675 7.325; A 0.775 7.925 0.704289 7.895711 0.675 7.825; A 4.925 3.575 4.995711 3.604289 5.025 3.675; A 5.025 7.825 4.995711 7.895711 4.925 7.925; A 6.55 4.875 6.620711 4.904289 6.65 4.975; A 6.65 6.525 6.620711 6.595711 6.55 6.625; CN -4.4 4.7 -2.85 4.7; CN 2.6 5.75 4.15 5.75";
const SILK_F: &str = "-5.025 7.825 -5.025 7.225; -4.325 7.925 -4.925 7.925; 0.788397 3.575 -0.75 3.575; 2.642949 2.658975 1.288397 3.441026; 4.681346 2.525 3.142949 2.525; 6.725 2.525 6.125 2.525; 6.725 6.875 6.125 6.875; 6.825 3.225 6.825 2.625; 6.825 6.775 6.825 6.175; A -4.925 7.925 -4.995711 7.895711 -5.025 7.825; A 1.288397 3.441026 1.047216 3.540926 0.788397 3.575; A 2.642949 2.658975 2.884131 2.559086 3.142949 2.525; A 6.725 2.525 6.795711 2.554289 6.825 2.625; A 6.825 6.775 6.795711 6.845711 6.725 6.875";
const SILK_B: &str = "-6.825 2.625 -6.825 3.225; -6.825 6.175 -6.825 6.775; -6.125 2.525 -6.725 2.525; -6.125 6.875 -6.725 6.875; -3.142949 2.525 -4.681346 2.525; -1.288397 3.441026 -2.642949 2.658975; 0.75 3.575 -0.788397 3.575; 4.925 7.925 4.325 7.925; 5.025 7.225 5.025 7.825; A -6.825 2.625 -6.795711 2.554289 -6.725 2.525; A -6.725 6.875 -6.795711 6.845711 -6.825 6.775; A -3.142949 2.525 -2.884135 2.559092 -2.642949 2.658975; A -0.788397 3.575 -1.047216 3.540926 -1.288397 3.441026; A 5.025 7.825 4.995711 7.895711 4.925 7.925";
const CUSTOM_POLY: &str = "-0.19509 -0.980785 -0.382683 -0.92388 -0.55557 -0.83147 -2.35557 0.21853 -2.507107 0.342893 -2.63147 0.49443 -2.72388 0.667317 -2.780785 0.85491 -2.8 1.05 -2.780785 1.24509 -2.72388 1.432683 -2.63147 1.60557 -2.507107 1.757107 -2.35557 1.88147 -2.182683 1.97388 -1.99509 2.030785 -1.8 2.05 -1.60491 2.030785 -1.417317 1.97388 -1.24443 1.88147 0.55557 0.83147 0.707107 0.707107 0.83147 0.55557 0.92388 0.382683 0.980785 0.19509 1 0 0.980785 -0.19509 0.92388 -0.382683 0.83147 -0.55557 0.707107 -0.707107 0.55557 -0.83147 0.382683 -0.92388 0.19509 -0.980785 0 -1";
const LAYERS_ALL: &str = "\"*.Cu\" \"*.Mask\"";

fn push_custom_solder_pad(
    w: &mut SexprWriter,
    name: &str,
    xy: [f64; 2],
    rot: f64,
    layer: &str,
    net: &NetRef,
    mx: bool,
) {
    w.raw("\n  (pad ").quoted(name).atom("smd custom").at(xy, Some(rot)).raw(" (size 1 1) (layers ").quoted(layer)
        .raw(") (thermal_bridge_angle 90) (options (clearance outline) (anchor circle))\n    (primitives (gr_poly (pts");
    let mut it = CUSTOM_POLY.split_whitespace();
    while let (Some(x), Some(y)) = (it.next(), it.next()) {
        w.raw(" (xy ");
        if !mx || x == "0" {
            w.raw(x);
        } else if let Some(r) = x.strip_prefix('-') {
            w.raw(r);
        } else {
            w.raw("-").raw(x);
        }
        w.atom(y).close();
    }
    w.raw(") (width 0.1) (fill yes)))").net(net).close();
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    if p.flag("hotswap") && p.flag("reversible") {
        return Err(GeneratorError::rejected(
            SPEC.source,
            Some("reversible"),
            "switch_gateron_ks27_ks33: reversible hotswap has overlapping 3 mm drills; use reversible: false or hotswap: false with solder: true",
        ));
    }
    for name in [
        "switch_3dmodel_xyz_scale",
        "hotswap_3dmodel_xyz_offset",
        "hotswap_3dmodel_xyz_scale",
        "hotswap_3dmodel_xyz_rotation",
        "keycap_3dmodel_xyz_offset",
        "keycap_3dmodel_xyz_scale",
        "keycap_3dmodel_xyz_rotation",
    ] {
        p.vec3(name)?;
    }
    let (hotswap, reversible, side) = (p.flag("hotswap"), p.flag("reversible"), p.side());
    // Combined hotswap and solder moves the solder holes to the other side.
    let solder_y_sign = if hotswap && p.flag("solder") {
        -1.0
    } else {
        1.0
    };
    // KS-33 feet define the mounting plane; hotswap mounts opposite the footprint.
    let mut courtyard = [-7.0_f64, -7.0, 7.0, 7.0];
    if hotswap {
        let ow = if side == "F" {
            p.number("outer_pad_width_front")
        } else {
            p.number("outer_pad_width_back")
        };
        // Outer pad center shifts outward from ±8.05 when width differs from 2.6 mm,
        // placing its outer edge at 6.75 + ow; inner pad reaches ±7.55 (+0.25 = ±7.80).
        // The fixed socket body outline (FAB_F/FAB_B) reaches ±8.45 regardless of
        // pad width, so the hotswap side keeps an 8.70 mm floor.
        let hx = (6.75 + ow + 0.25).max(8.45 + 0.25);
        if side == "F" {
            courtyard[0] = -7.80;
            courtyard[2] = hx;
        } else {
            courtyard[0] = -hx;
            courtyard[2] = 7.80;
        }
        courtyard[3] = 8.175;
    }
    if p.flag("solder") {
        // Solder pad (2.1 mm at y = ±5.75) reaches ±6.80 mm (+0.25 mm = ±7.05 mm).
        if solder_y_sign < 0.0 {
            courtyard[1] = courtyard[1].min(-7.05);
        } else {
            courtyard[3] = courtyard[3].max(7.05);
        }
    }

    let (model_cx, model_z, back) = (60.0, 3.25, side == "B");
    let model_rot = p
        .vec3("switch_3dmodel_xyz_rotation")?
        .unwrap_or(match (hotswap, back) {
            (true, true) => [180.0, 0.0, 0.0],
            (true, false) => [0.0, 180.0, 0.0],
            (false, true) => [0.0, 0.0, 180.0],
            (false, false) => [0.0, 0.0, 0.0],
        });
    let model_off = p.vec3("switch_3dmodel_xyz_offset")?.unwrap_or([
        if back == hotswap { -model_cx } else { model_cx },
        0.0,
        if hotswap {
            model_z - p.number("pcb_thickness")
        } else {
            -model_z
        },
    ]);
    let (rot, mut w) = (p.rotation(), SexprWriter::kicad7(16 * 1024, p.rotation()));
    let c3 = |k| [0, 1, 2].map(|i| p.component(k, i));

    w.fp_head(
        "ceoloide:switch_gateron_ks27_ks33",
        side_layer(side, "Cu"),
        p,
    )
    .ref_prop(p, [0.0, 8.8], Some(rot), side_layer(side, "SilkS"))
    .raw(if p.flag("allow_soldermask_bridges") {
        "\n  (attr exclude_from_pos_files exclude_from_bom allow_soldermask_bridges)"
    } else {
        "\n  (attr exclude_from_pos_files exclude_from_bom)"
    })
    .tht(
        "",
        "circle",
        [0.0, 0.0],
        [5.6, 5.6],
        Drill::Circle(5.1),
        p.flag("include_centerhole_net")
            .then(|| p.net("CENTERHOLE")),
    );

    emit_courtyard_rect(&mut w, side, reversible, courtyard);

    if p.flag("include_corner_marks") {
        w.style(StrokeStyle::StrokeLayer)
            .draw("Dwgs.User", "0.15", CORNER_MARKS_KS);
    }
    if p.flag("include_keycap") {
        emit_keycap_rect(&mut w, p, StrokeStyle::LayerStroke);
    }
    if p.flag("include_led_outline") {
        let (x1, x2) = if side == "B" {
            (-3.2, 1.8)
        } else {
            (-1.8, 3.2)
        };
        w.style(StrokeStyle::StrokeLayer).rect(
            [x1, -6.3, x2, -4.05],
            "Dwgs.User",
            0.15,
            Some("none"),
        );
    }
    if p.flag("include_stem_outline") {
        w.style(StrokeStyle::StrokeLayer)
            .draw("Dwgs.User", "0.001", STEM_LEFT)
            .draw_mx("Dwgs.User", "0.001", STEM_LEFT)
            .draw("Dwgs.User", "0", STEM_CROSS);
    }
    if hotswap {
        let (from_net, to_net) = (p.net("from"), p.net("to"));
        if reversible || side == "F" {
            let ow = p.number("outer_pad_width_front");
            w.tht(
                if reversible { "" } else { "1" },
                "circle",
                [-2.6, 5.75],
                [3.5, 3.5],
                Drill::Circle(3.0),
                Some(from_net),
            )
            .tht(
                "2",
                "circle",
                [4.4, 4.7],
                [3.5, 3.5],
                Drill::Circle(3.0),
                Some(to_net),
            )
            .smd_r(
                "2",
                [7.35 - (2.6 - ow) / 2.0, 4.7],
                [ow + 1.4, 2.5],
                "\"F.Cu\"",
                0.1,
                Some(to_net),
            )
            .smd_r(
                "",
                [8.05 - (2.6 - ow) / 2.0, 4.7],
                [ow, 2.5],
                "\"F.Paste\" \"F.Mask\"",
                0.1,
                None,
            );
            if !reversible {
                w.smd_r(
                    "1",
                    [-5.55, 5.75],
                    [4.0, 2.5],
                    "\"F.Cu\"",
                    0.1,
                    Some(from_net),
                )
                .smd_r(
                    "",
                    [-6.25, 5.75],
                    [2.6, 2.5],
                    "\"F.Paste\" \"F.Mask\"",
                    0.1,
                    None,
                );
            } else {
                w.smd_r(
                    "1",
                    [-6.25, 5.75],
                    [2.6, 2.5],
                    "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
                    0.1,
                    Some(from_net),
                );
            }
            if p.flag("include_socket_silks") {
                w.style(StrokeStyle::StrokeLayer)
                    .draw("F.SilkS", "0.15", SILK_F);
                if !reversible {
                    w.draw("F.SilkS", "0.15", "A -5.025 3.675 -4.995711 3.604289 -4.925 3.575; -5.025 4.275 -5.025 3.675; -4.325 3.575 -4.925 3.575");
                }
            }
            if p.flag("include_socket_fabs") {
                w.style(StrokeStyle::StrokeLayer)
                    .draw("F.Fab", "0.001", FAB_F);
            }
        }
        if reversible || side == "B" {
            let ow = p.number("outer_pad_width_back");
            w.tht(
                "1",
                "circle",
                [-4.4, 4.7],
                [3.5, 3.5],
                Drill::Circle(3.0),
                Some(from_net),
            )
            .tht(
                if reversible { "" } else { "2" },
                "circle",
                [2.6, 5.75],
                [3.5, 3.5],
                Drill::Circle(3.0),
                Some(to_net),
            )
            .smd_r(
                "1",
                [-7.35 + (2.6 - ow) / 2.0, 4.7],
                [ow + 1.4, 2.5],
                "\"B.Cu\"",
                0.1,
                Some(from_net),
            )
            .smd_r(
                "",
                [-8.05 + (2.6 - ow) / 2.0, 4.7],
                [ow, 2.5],
                "\"B.Paste\" \"B.Mask\"",
                outer_pad_rratio(2.5, ow),
                None,
            );
            if !reversible {
                w.smd_r("2", [5.55, 5.75], [4.0, 2.5], "\"B.Cu\"", 0.1, Some(to_net))
                    .smd_r(
                        "",
                        [6.25, 5.75],
                        [2.6, 2.5],
                        "\"B.Paste\" \"B.Mask\"",
                        0.1,
                        None,
                    );
            } else {
                w.smd_r(
                    "2",
                    [6.25, 5.75],
                    [2.6, 2.5],
                    "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
                    0.1,
                    Some(to_net),
                );
            }
            if p.flag("include_socket_silks") {
                w.style(StrokeStyle::StrokeLayer)
                    .draw("B.SilkS", "0.15", SILK_B);
                if !reversible {
                    w.draw("B.SilkS", "0.15", "A 4.925 3.575 4.995711 3.604289 5.025 3.675; 5.025 3.675 5.025 4.275; 4.925 3.575 4.325 3.575");
                }
            }
            if p.flag("include_socket_fabs") {
                w.style(StrokeStyle::StrokeLayer)
                    .draw("B.Fab", "0.001", FAB_B);
            }
        }
        w.model_p(
            p,
            "hotswap",
            c3("hotswap_3dmodel_xyz_offset"),
            c3("hotswap_3dmodel_xyz_rotation"),
        );
    }
    if p.flag("solder") {
        let (fn_, tn) = (p.net("from"), p.net("to"));
        if reversible && p.flag("include_custom_solder_pads") {
            let (y47, y575, left_mx) = if hotswap {
                (-4.7, -5.75, false)
            } else {
                (4.7, 5.75, true)
            };
            w.tht_at(
                "",
                "circle",
                ([-4.4, y47], None),
                [1.8, 1.8],
                Drill::Circle(1.25),
                (LAYERS_ALL, Some(fn_)),
            )
            .tht_at(
                "",
                "circle",
                ([-2.6, y575], None),
                [1.8, 1.8],
                Drill::Circle(1.25),
                (LAYERS_ALL, Some(fn_)),
            );
            let p1 = if hotswap { [-2.6, -5.75] } else { [-4.4, 4.7] };
            let p2 = if hotswap { [2.6, -5.75] } else { [4.4, 4.7] };
            for l in ["F.Cu", "B.Cu"] {
                push_custom_solder_pad(&mut w, "1", p1, rot, l, fn_, left_mx);
            }
            w.tht_at(
                "",
                "circle",
                ([2.6, y575], None),
                [1.8, 1.8],
                Drill::Circle(1.25),
                (LAYERS_ALL, Some(tn)),
            )
            .tht_at(
                "",
                "circle",
                ([4.4, y47], None),
                [1.8, 1.8],
                Drill::Circle(1.25),
                (LAYERS_ALL, Some(tn)),
            );
            for l in ["F.Cu", "B.Cu"] {
                push_custom_solder_pad(&mut w, "2", p2, rot, l, tn, !left_mx);
            }
        } else {
            if reversible || side == "F" {
                w.tht(
                    "1",
                    "circle",
                    [-4.4, solder_y_sign * 4.7],
                    [2.1, 2.1],
                    Drill::Circle(1.25),
                    Some(fn_),
                )
                .tht(
                    "2",
                    "circle",
                    [2.6, solder_y_sign * 5.75],
                    [2.1, 2.1],
                    Drill::Circle(1.25),
                    Some(tn),
                );
            }
            if reversible || side == "B" {
                w.tht(
                    "1",
                    "circle",
                    [-2.6, solder_y_sign * 5.75],
                    [2.1, 2.1],
                    Drill::Circle(1.25),
                    Some(fn_),
                )
                .tht(
                    "2",
                    "circle",
                    [4.4, solder_y_sign * 4.7],
                    [2.1, 2.1],
                    Drill::Circle(1.25),
                    Some(tn),
                );
            }
        }
    }
    w.model_p(p, "switch", model_off, model_rot)
        .model_p(
            p,
            "keycap",
            c3("keycap_3dmodel_xyz_offset"),
            c3("keycap_3dmodel_xyz_rotation"),
        )
        .raw("\n  )\n");
    Ok(w.finish())
}
