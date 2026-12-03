//! `infused-kim/trackpoint_mount`
//!
//! Ported from `trackpoint_mount.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::RenderContext;
use crate::error::GeneratorError;
use crate::generators::util::ModelDefaults;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "TP"),
    bool("reverse", false),
    num("drill", 5.5),
    num("outline", 0.25),
    bool("show_outline_t430", false),
    bool("show_outline_x240", false),
    bool("show_outline_t460s", false),
    bool("show_board", false),
    str("tp_3dmodel_side", ""),
    model_i(
        "tp_cap",
        "${KIPRJMOD}/models/boardstudio/infused-kim/trackpoint/TP_Cap_Red_T460S.step"
    ),
    model_i(
        "tp_extension",
        "${KIPRJMOD}/models/boardstudio/infused-kim/trackpoint/TP_Extension_Red_T460S_h10.5_md0.0_pcb1.6.step"
    ),
    model_i(
        "tp",
        "${KIPRJMOD}/models/boardstudio/infused-kim/trackpoint/TP_Red_T460S_platform_z_offset_+0.0_pcb_offset_-2.0.step"
    ),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/trackpoint_mount",
    display_name: "trackpoint mount",
    kind: PartKind::Custom,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim",
    },
    body: crate::registry::Body::Text(body),
};

const T430_F: &str = "-4.5 -12.75 -9.5 -7.25; -9.5 7.25 -4.5 12.75; 6.5 8 6.5 -8; 9.5 -8 9.5 -12.75; -9.5 7.25 -9.5 -7.25; 9.5 -12.75 -4.5 -12.75; 9.5 12.75 -4.5 12.75; 9.5 -8 6.5 -8; 9.5 8 9.5 12.75; 9.5 8 6.5 8; 8.5 5.5 8.5 -5.5; 8.5 -5.5 6.5 -5.5; 8.5 5.5 6.5 5.5";
const T430_B: &str = "@B.Fab 0.2; -4.5 12.75 -9.5 7.25; @B.Fab 0.12; 9.5 -8 9.5 -12.75; @B.Fab 0.2; 9.5 8 9.5 12.75; 6.5 -8 6.5 8; 9.5 -12.75 -4.5 -12.75; -9.5 -7.25 -4.5 -12.75; @B.Fab 0.12; 9.5 -8 6.5 -8; @B.Fab 0.2; 9.5 8 6.5 8; -9.5 -7.25 -9.5 7.25; 9.5 12.75 -4.5 12.75; 8.5 -5.5 8.5 5.5; 8.5 -5.5 6.5 -5.5; 8.5 5.5 6.5 5.5";
const X240_F: &str = "12.25 -6.5 6.75 -6.5; 12.25 6.5 6.75 6.5; 12.25 6.5 12.25 -6.5; 6.75 11.5 -6.75 11.5; 6.75 -11.5 -6.75 -11.5; -6.75 11.5 -6.75 -11.5; 6.75 11.5 6.75 -11.5";
const X240_B: &str = "12.25 -6.5 6.75 -6.5; 12.25 -6.5 12.25 6.5; 6.75 -11.5 -6.75 -11.5; 6.75 11.5 -6.75 11.5; -6.75 -11.5 -6.75 11.5; 6.75 -11.5 6.75 11.5; 12.25 6.5 6.75 6.5";
const X240_BOARD: &str = "39.25 12 23.25 12; 23.25 5.5 23.25 12; 23.25 -5.5 23.25 5.5; 23.25 5.5 12.25 5.5; 23.25 -5.5 12.25 -5.5; 39.25 -22 39.25 12; 39.25 -22 23.25 -22; 23.25 -22 23.25 -5.5; 12.25 -5.5 12.25 5.5";
const T460S_F: &str = "2.75 6.5 6.25 3; 2.75 11.5 -2.75 11.5; -6.25 3 -6.25 -3; 6.25 3 6.25 -3; 2.75 -11.5 -2.75 -11.5; 2.75 6.5 2.75 11.5; -2.75 6.5 -2.75 11.5; -2.75 -11.5 -2.75 -6.5; 2.75 -11.5 2.75 -6.5; -2.75 6.5 -6.25 3; 6.25 -3 2.75 -6.5; -6.25 -3 -2.75 -6.5";
const T460S_B: &str = "-6.25 -3 -2.75 -6.5; 6.25 -3 2.75 -6.5; 2.75 6.5 6.25 3; -2.75 6.5 -6.25 3; 6.25 3 6.25 -3; 2.75 11.5 -2.75 11.5; -6.25 3 -6.25 -3; 2.75 -11.5 -2.75 -11.5; -2.75 6.5 -2.75 11.5; 2.75 6.5 2.75 11.5; -2.75 -11.5 -2.75 -6.5; 2.75 -11.5 2.75 -6.5";
const T460S_BOARD: &str = "38.25 12.25 22.25 12.25; 22.25 2.75 22.25 12.25; 22.25 -2.75 22.25 2.75; 22.25 2.75 6.25 2.75; 22.25 -2.75 6.25 -2.75; 38.25 -22.25 38.25 12.25; 38.25 -22.25 22.25 -22.25; 22.25 -22.25 22.25 -2.75; 6.25 -2.75 6.25 2.75";

fn body(p: &RenderContext<'_>) -> Result<String> {
    // The bundled extension crosses the PCB with a 5 mm outer diameter.
    const DEFAULT_EXT: &str = "${KIPRJMOD}/models/boardstudio/infused-kim/trackpoint/TP_Extension_Red_T460S_h10.5_md0.0_pcb1.6.step";
    let (drill, outline) = (p.number("drill"), p.number("outline"));
    if drill < 5.0
        && p.text("tp_extension_3dmodel_filename") == DEFAULT_EXT
        && p.vec3("tp_extension_3dmodel_xyz_scale")?.is_none()
        && p.vec3("tp_extension_3dmodel_xyz_rotation")?.is_none()
        && p.vec3("tp_extension_3dmodel_xyz_offset")?.is_none()
    {
        return Err(GeneratorError::rejected(
            SPEC.source,
            Some("drill"),
            "The bundled trackpoint extension requires a center drill of at least 5 mm. Select a compatible extension model or drill size.",
        ));
    }
    let (size, side, reverse) = (drill + outline * 2.0, p.side(), p.flag("reverse"));
    let (t430, x240, t460s) = (
        p.flag("show_outline_t430"),
        p.flag("show_outline_x240"),
        p.flag("show_outline_t460s"),
    );

    let mut w = SexprWriter::kicad5(8192, 180.0);
    w.mod_head("trackpoint_mount_t430", "6449FFC5", p, Some("virtual"))
        .ref_text(p, [0.0, 0.0], None, side_layer(side, "SilkS"));

    if side == "F" || reverse {
        for &(y, cx, mx) in &[
            (-9.75, -2.15, -1.9),
            (9.75, -2.15, -1.9),
            (0.0, -3.95, -3.7),
        ] {
            w.circle([0.0, y], [cx, y], "F.CrtYd", 0.05, None).circle(
                [0.0, y],
                [mx, y],
                "Cmts.User",
                0.15,
                None,
            );
        }
        w.text_ex(
            "user",
            "%R",
            false,
            ([0.0, 0.0], Some(180.0)),
            "F.Fab",
            crate::sexpr_writer::TextStyle {
                font: [1.0, 1.0, 0.15],
                justify: None,
                unlocked: false,
            },
        );
        if t430 {
            w.draw("F.Fab", "0.2", T430_F);
        }
        if x240 {
            w.draw("F.Fab", "0.2", X240_F);
        }
        if t460s {
            w.draw("F.Fab", "0.2", T460S_F);
        }
    }
    if side == "B" || reverse {
        w.circle([0.0, 0.0], [-3.95, 0.0], "B.CrtYd", 0.05, None)
            .circle([0.0, 0.0], [-3.7, 0.0], "Cmts.User", 0.15, None)
            .circle([0.0, 9.75], [-2.15, 9.75], "B.CrtYd", 0.05, None)
            .circle([0.0, -9.75], [-2.15, -9.75], "B.CrtYd", 0.05, None);
        if t430 {
            w.draw("B.Fab", "0.2", T430_B);
        }
        if x240 {
            w.draw("B.Fab", "0.2", X240_B);
        }
        if t460s {
            w.draw("B.Fab", "0.2", T460S_B);
        }
    }
    if p.flag("show_board") {
        if x240 {
            w.draw("Dwgs.User", "0.2", X240_BOARD);
        }
        if t460s {
            w.draw("Dwgs.User", "0.2", T460S_BOARD);
        }
    }
    w.model_inf(
        p,
        "tp_cap",
        "tp_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [0.0, 0.0, 0.0],
            offset_f: [0.0, 0.0, 10.5],
            rotation_b: [0.0, 180.0, 0.0],
            offset_b: [0.0, 0.0, -12.1],
        },
    )?
    .model_inf(
        p,
        "tp_extension",
        "tp_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [0.0, 0.0, 0.0],
            offset_f: [0.0, 0.0, 0.0],
            rotation_b: [0.0, 180.0, 0.0],
            offset_b: [0.0, 0.0, -1.6],
        },
    )?
    .model_inf(
        p,
        "tp",
        "tp_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [0.0, 0.0, 180.0],
            offset_f: [0.0, 0.0, 0.0],
            rotation_b: [0.0, 0.0, 0.0],
            offset_b: [0.0, 0.0, 0.0],
        },
    )?
    .tht(
        "",
        "circle",
        [0.0, -9.75],
        [3.8, 3.8],
        Drill::Circle(2.2),
        None,
    )
    .raw("\n  (pad 1 np_thru_hole circle (at 0 0 180) (size")
    .pair(size, size)
    .raw(") (drill")
    .num(drill)
    .raw(") (layers *.Cu *.Mask))")
    .tht(
        "",
        "circle",
        [0.0, 9.75],
        [3.8, 3.8],
        Drill::Circle(2.2),
        None,
    )
    .raw("\n  )\n");
    Ok(w.finish())
}
