//! `ceoloide/switch_choc_v1_v2`
//!
//! Ported from `switch_choc_v1_v2.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Authors: @ergogen + @infused-kim, @ceoloide, @grazfather, @nxtk improvements
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::error::GeneratorError;
use crate::generators::switch_shared::{
    CORNER_MARKS, emit_keycap_rect, emit_switch_routes, outer_pad_rratio,
};
use crate::generators::util::emit_courtyard_rect_faces;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, KeycapParameters, License};
use crate::sexpr_writer::{Drill, SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "S"), num("pcb_thickness", 1.6), bool("reversible", false),
    bool("hotswap_pads_same_side", false), bool("include_traces_vias", true), num("trace_width", 0.2),
    num("via_size", 0.6), num("via_drill", 0.3), bool("locked_traces_vias", false), bool("hotswap", true),
    bool("include_plated_holes", false), bool("include_stabilizer_nets", false), bool("include_centerhole_net", false),
    bool("solder", false), num("outer_pad_width_front", 2.6), num("outer_pad_width_back", 2.6),
    bool("include_keycap", true), num("keycap_width", 18.0), num("keycap_height", 18.0),
    bool("include_corner_marks", false), bool("include_choc_v1_led_cutout_marks", false),
    bool("include_choc_v2_led_cutout_marks", false), bool("include_stabilizer_pad", true),
    bool("oval_stabilizer_pad", false), bool("choc_v1_support", true), bool("choc_v2_support", true),
    num("choc_v1_stabilizers_diameter", 1.9), num("center_hole_diameter", 0.0), bool("allow_soldermask_bridges", true),
    model_c("switch", "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Switch.step", "[]", "[]", "[1,1,1]"),
    model_c("hotswap", "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Hotswap.step", "[]", "[]", "[1,1,1]"),
    model_c("keycap", "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Keycap_MBK_Black_1u.step", "[]", "[]", "[1,1,1]"),
    nets["from", "to"], net_defaults[("CENTERHOLE", "GND"), ("LEFTSTAB", "D1"), ("RIGHTSTAB", "D2")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/switch_choc_v1_v2",
    display_name: "switch choc v1 v2",
    kind: PartKind::Switch,
    matrix_terminals: Some(("from", "to")),
    keycap_parameters: Some(KeycapParameters {
        width: "keycap_width",
        height: "keycap_height",
    }),
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@ergogen + @infused-kim, @ceoloide, @grazfather, @nxtk improvements",
    },
    body: crate::registry::Body::Text(body),
};

const ROUTES_UNPLATED: &str = "F.Cu from: 3.275 -5.95 1.2 -3.875; 1.2 -3.875 0 -3.875; V 0 -3.875|B.Cu from: -1.2 -3.875 0 -3.875; -3.275 -5.95 -1.2 -3.875|F.Cu to: -6.421 -1.896 -2.154 -1.896; -0.975 -3.075 0 -3.075; -8.275 -3.75 -6.421 -1.896; -2.154 -1.896 -0.975 -3.075; V 0 -3.075|B.Cu to: 2.140166 -1.896 0.961166 -3.075; 6.421 -1.896 2.140166 -1.896; 0.961166 -3.075 0 -3.075; 8.275 -3.75 6.421 -1.896";
const ROUTES_SAME_SIDE: &str = "F.Cu from: 3.275 -5.95 7.775 -5.95; V 7.775 -5.95|B.Cu from: 7.775 -3.75 7.775 -5.95|F.Cu to: -7.775 -3.75 -7.775 -5.95; V -7.775 -5.95|B.Cu to: -3.275 -5.95 -7.775 -5.95";
const SILK_F: &str = "-7 -5.6 -7 -6.2; -7 -6.2 -2.52 -6.2; -2 -6.78 -2 -7.7; -1.5 -8.2 -2 -7.7; 1.5 -8.2 -1.5 -8.2; 2 -7.7 1.5 -8.2; A -2 -6.78 -2.139878 -6.382304 -2.52 -6.2; -7 -1.5 -7 -2; -2.5 -1.5 -7 -1.5; -2.5 -2.2 -2.5 -1.5; 1.5 -3.7 -0.8 -3.7; 2 -4.2 1.5 -3.7; A -2.5 -2.22 -1.956518 -3.312082 -0.8 -3.7";
const SILK_B: &str = "-1.5 -8.2 -2 -7.7; 1.5 -8.2 -1.5 -8.2; 2 -7.7 1.5 -8.2; 2 -7.7 2 -6.78; 2.52 -6.2 7 -6.2; 7 -6.2 7 -5.6; A 2.52 -6.2 2.139878 -6.382304 2 -6.78; -1.5 -3.7 -2 -4.2; 0.8 -3.7 -1.5 -3.7; 2.5 -1.5 2.5 -2.2; 7 -1.5 2.5 -1.5; 7 -2 7 -1.5; A 0.8 -3.7 1.956518 -3.312082 2.5 -2.22";
const LAYERS_ALL: &str = "\"*.Cu\" \"*.Mask\"";

fn body(p: &RenderContext<'_>) -> Result<String> {
    let models = Models::resolve(p)?;
    let switch = Switch {
        p,
        side: p.side(),
        reversible: p.flag("reversible"),
        hotswap: p.flag("hotswap"),
        solder: p.flag("solder"),
        plated: p.flag("include_plated_holes"),
    };
    let rot = p.rotation();
    let mut w = SexprWriter::kicad7(16 * 1024, rot);
    let side = switch.side;
    w.fp_head("ceoloide:switch_choc_v1_v2", side_layer(side, "Cu"), p)
        .ref_prop(p, [0.0, 8.8], Some(rot), side_layer(side, "SilkS"))
        .raw(if p.flag("allow_soldermask_bridges") {
            "\n  (attr exclude_from_pos_files exclude_from_bom allow_soldermask_bridges)"
        } else {
            "\n  (attr exclude_from_pos_files exclude_from_bom)"
        });
    switch.emit_courtyard(&mut w);
    switch.emit_mounting_holes(&mut w);
    switch.emit_switch_details(&mut w);
    if switch.hotswap {
        switch.emit_hotswap(&mut w);
        models.emit_hotswap(&mut w, p)?;
    }
    if switch.solder {
        switch.emit_solder(&mut w);
    }
    models.emit_switch_and_keycap(&mut w, p)?;
    w.raw("\n  )\n");
    if switch.reversible && switch.hotswap && p.flag("include_traces_vias") && !switch.plated {
        let routes = if p.flag("hotswap_pads_same_side") {
            ROUTES_SAME_SIDE
        } else {
            ROUTES_UNPLATED
        };
        emit_switch_routes(&mut w, p, routes);
    }
    Ok(w.finish())
}

struct Switch<'a, 'p> {
    p: &'a RenderContext<'p>,
    side: &'a str,
    reversible: bool,
    hotswap: bool,
    solder: bool,
    plated: bool,
}

impl Switch<'_, '_> {
    fn faces(&self) -> impl Iterator<Item = (&'static str, f64)> {
        [("F", 1.0), ("B", -1.0)]
            .into_iter()
            .filter(|(face, _)| self.reversible || self.side == *face)
    }

    fn emit_courtyard(&self, w: &mut SexprWriter) {
        // Per-face bounds: the front outer pad sits on the left and the back outer
        // pad on the right, so each face extends only toward its own pads. The
        // 19.65 mm union stays the definition-level envelope; emitting it on both
        // faces would overlap adjacent keys at 18 mm pitch on each face.
        let mut bounds = [-7.0_f64, -7.0, 7.0, 7.0];
        if self.p.flag("choc_v1_support") {
            let allowance = if self.plated { 0.3 } else { 0.0 };
            let sz = self.p.number("choc_v1_stabilizers_diameter") + allowance;
            let reach = 5.5 + sz / 2.0 + 0.25;
            bounds[0] = bounds[0].min(-reach);
            bounds[2] = bounds[2].max(reach);
        }
        if self.hotswap {
            bounds[1] = bounds[1].min(-8.45);
        }
        if self.solder {
            // Solder pad "2" (2.032 mm circle at y = ±5.9) reaches ±6.916 mm (+0.25 mm = ±7.166 mm).
            if self.hotswap {
                bounds[3] = bounds[3].max(7.166);
            } else {
                bounds[1] = bounds[1].min(-7.166);
            }
        }
        let (mut front, mut back) = (bounds, bounds);
        if self.hotswap {
            // Outer pad center shifts outward from ±8.275 when width differs from 2.6 mm,
            // placing its outer edge at 6.975 + ow.
            if self.reversible || self.side == "F" {
                front[0] = front[0].min(-(6.975 + self.p.number("outer_pad_width_front") + 0.25));
            }
            if self.reversible || self.side == "B" {
                back[2] = back[2].max(6.975 + self.p.number("outer_pad_width_back") + 0.25);
            }
        }
        emit_courtyard_rect_faces(w, self.side, self.reversible, front, back);
    }

    fn emit_mounting_holes(&self, w: &mut SexprWriter) {
        let p = self.p;
        let center_d = p.number("center_hole_diameter");
        let center_d = if center_d > 0.0 {
            center_d
        } else if p.flag("choc_v2_support") {
            5.0
        } else {
            3.4
        };
        let center_net =
            (self.plated && p.flag("include_centerhole_net")).then(|| p.net("CENTERHOLE"));
        let center_size = if self.plated {
            center_d + 0.3
        } else {
            center_d
        };
        let plating = self.plated.then_some(("", center_net));
        round_hole(w, [0.0, 0.0], center_d, center_size, plating);
        if p.flag("choc_v1_support") {
            let d = p.number("choc_v1_stabilizers_diameter");
            let sz = d + if self.plated { 0.3 } else { 0.0 };
            for x in [5.5, -5.5] {
                round_hole(w, [x, 0.0], d, sz, self.plated.then_some(("", None)));
            }
        }
    }

    fn emit_switch_details(&self, w: &mut SexprWriter) {
        let p = self.p;
        if p.flag("include_corner_marks") {
            w.draw("Dwgs.User", "0.15", CORNER_MARKS);
        }
        if p.flag("include_keycap") {
            emit_keycap_rect(w, p, StrokeStyle::LayerStroke);
        }
        if p.flag("include_stabilizer_pad") && p.flag("choc_v2_support") {
            self.emit_v2_stabilizers(w);
        }
        if p.flag("include_choc_v1_led_cutout_marks") {
            w.raw("\n  (fp_rect (start -2.65 6.325) (end 2.65 3.075) (layer \"Dwgs.User\") (width 0.15) (stroke (width 0.15) (type solid)) (fill none))");
        }
        if p.flag("include_choc_v2_led_cutout_marks") {
            w.raw("\n  (fp_rect (start -2.75 6.405) (end 2.75 3.455) (layer \"Dwgs.User\") (width 0.15) (stroke (width 0.15) (type solid)) (fill none))");
        }
    }

    fn emit_v2_stabilizers(&self, w: &mut SexprWriter) {
        let p = self.p;
        let swapped = self.hotswap && self.solder;
        for (face, net_name, x) in [("F", "RIGHTSTAB", 5.0), ("B", "LEFTSTAB", -5.0)] {
            if !(self.reversible || swapped || self.side == face) {
                continue;
            }
            let x = if swapped { -x } else { x };
            let net = if swapped {
                Some(p.net("to"))
            } else {
                p.flag("include_stabilizer_nets").then(|| p.net(net_name))
            };
            if p.flag("oval_stabilizer_pad") {
                w.tht(
                    "",
                    "oval",
                    [x, 5.15],
                    [2.4, 1.2],
                    Drill::Oval(1.6, 0.4),
                    net,
                );
            } else {
                let xr = if x < 0.0 { "-5.00" } else { "5.00" };
                w.pad_raw_x(
                    "",
                    "thru_hole",
                    "circle",
                    (xr, 5.15),
                    [1.9, 1.9],
                    (LAYERS_ALL, Some(1.6), net),
                );
            }
        }
    }

    fn emit_hotswap(&self, w: &mut SexprWriter) {
        let (from, to) = (self.p.net("from"), self.p.net("to"));
        let center = if self.reversible {
            ("", None)
        } else {
            ("1", Some(from))
        };
        let size = if self.plated { 3.3 } else { 3.0 };
        round_hole(w, [0.0, -5.95], 3.0, size, self.plated.then_some(center));
        for (face, sign) in self.faces() {
            self.emit_hotswap_face(w, face, sign, [from, to]);
        }
    }

    fn emit_hotswap_face(
        &self,
        w: &mut SexprWriter,
        face: &str,
        sign: f64,
        [from, to]: [&NetRef; 2],
    ) {
        let front = face == "F";
        let (silk, width_param, layers, copper, paste_mask) = if front {
            (
                SILK_F,
                "outer_pad_width_front",
                "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
                "\"F.Cu\"",
                "\"F.Paste\" \"F.Mask\"",
            )
        } else {
            (
                SILK_B,
                "outer_pad_width_back",
                "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
                "\"B.Cu\"",
                "\"B.Paste\" \"B.Mask\"",
            )
        };
        w.draw(side_layer(face, "SilkS"), "0.15", silk);
        let ow = self.p.number(width_param);
        let shift = (2.6 - ow) / 2.0;
        let outer_x = |x: f64| if front { -x + shift } else { x - shift };
        let (hole_number, hole_net) = if front && self.reversible {
            ("1", from)
        } else {
            ("2", to)
        };
        let emit_peg_hole = |w: &mut SexprWriter| {
            let rot = self.p.rotation();
            let size = if self.plated { 3.3 } else { 3.0 };
            let plating = self.plated.then_some((hole_number, Some(hole_net)));
            w.rot(195.0 + rot);
            round_hole(w, [-sign * 5.0, -3.75], 3.0, size, plating);
            w.rot(rot);
        };
        // Keep the back unplated hole after its surface pads in the emitted footprint.
        if self.plated || front {
            emit_peg_hole(w);
        }
        if self.plated {
            if self.reversible {
                let (number, net) = if front { ("2", to) } else { ("1", from) };
                let at = [sign * 3.245, -5.95];
                w.smd_r(number, at, [2.65, 2.15], layers, 0.1, Some(net));
            } else {
                let copper_at = [sign * 2.648, -5.95];
                let mask_at = [sign * 3.248, -5.95];
                w.smd_r("1", copper_at, [3.8, 2.15], copper, 0.1, Some(from))
                    .smd_r("", mask_at, [2.6, 2.15], paste_mask, 0.1, None);
            }
            let copper_at = [outer_x(7.6475), -3.75];
            let mask_at = [outer_x(8.2475), -3.75];
            let rr = outer_pad_rratio(2.15, ow);
            w.smd_r(
                hole_number,
                copper_at,
                [ow + 1.2, 2.15],
                copper,
                0.1,
                Some(hole_net),
            )
            .smd_r("", mask_at, [ow, 2.15], paste_mask, rr, None);
        } else {
            let (net1, net2) = if !front && self.p.flag("hotswap_pads_same_side") {
                (to, from)
            } else {
                (from, to)
            };
            let inner = [sign * 3.275, -5.95];
            if self.reversible {
                let corner = if front { "bottom_right" } else { "bottom_left" };
                w.smd_chamfer("1", inner, [2.6, 2.6], layers, 0.455, (corner, Some(net1)));
            } else {
                w.smd("1", inner, [2.6, 2.6], layers, Some(net1));
            }
            w.smd("2", [outer_x(8.275), -3.75], [ow, 2.6], layers, Some(net2));
            if !front {
                emit_peg_hole(w);
            }
        }
    }

    fn emit_solder(&self, w: &mut SexprWriter) {
        let sign = if self.hotswap { 1.0 } else { -1.0 };
        let rot = self.p.rotation();
        let (from, to) = (self.p.net("from"), self.p.net("to"));
        w.rot(195.0 + rot);
        round_hole(w, [0.0, sign * 5.9], 1.27, 2.032, Some(("2", Some(from))));
        for (_, face_sign) in self.faces() {
            let at = [face_sign * sign * 5.0, sign * 3.8];
            round_hole(w, at, 1.27, 2.032, Some(("1", Some(to))));
        }
        w.rot(rot);
    }
}

fn round_hole(
    w: &mut SexprWriter,
    at: [f64; 2],
    drill: f64,
    size: f64,
    plated: Option<(&str, Option<&NetRef>)>,
) {
    let drill = Drill::Circle(drill);
    if let Some((number, net)) = plated {
        w.tht(number, "circle", at, [size; 2], drill, net);
    } else {
        w.npth("circle", at, [size; 2], drill);
    }
}

struct Models<'a> {
    switch: &'a str,
    hotswap: &'a str,
    keycap: &'a str,
    switch_rotation: [f64; 3],
    switch_offset: [f64; 3],
    rotation: [f64; 3],
    thickness: f64,
}

impl<'a> Models<'a> {
    fn resolve(p: &'a RenderContext<'_>) -> Result<Self> {
        const DEFAULT_SWITCH: &str =
            "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Switch.step";
        const DEFAULT_HOTSWAP: &str =
            "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Hotswap.step";
        const DEFAULT_KEYCAP: &str =
            "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Keycap_MBK_Black_1u.step";
        for name in [
            "switch_3dmodel_xyz_scale",
            "hotswap_3dmodel_xyz_scale",
            "keycap_3dmodel_xyz_scale",
        ] {
            p.vec3(name)?;
        }
        let mut switch = p.text("switch_3dmodel_filename");
        let mut hotswap = p.text("hotswap_3dmodel_filename");
        let mut keycap = p.text("keycap_3dmodel_filename");
        let mut switch_rotation = p.vec3("switch_3dmodel_xyz_rotation")?;
        let mut switch_offset = p.vec3("switch_3dmodel_xyz_offset")?;
        let side = p.side();
        let thickness = p.number("pcb_thickness");
        let rotation = if side == "B" {
            [180.0, 0.0, 0.0]
        } else {
            [0.0, 180.0, 0.0]
        };
        // Without Choc V1 support the bundled V1 models no longer match the footprint.
        if !p.flag("choc_v1_support") {
            if keycap == DEFAULT_KEYCAP {
                keycap = "";
            }
            if !p.flag("choc_v2_support") {
                if switch == DEFAULT_SWITCH {
                    switch = "";
                }
                if hotswap == DEFAULT_HOTSWAP {
                    hotswap = "";
                }
            } else if switch == DEFAULT_SWITCH {
                let automatic = switch_rotation.is_none()
                    && switch_offset.is_none()
                    && p.list("switch_3dmodel_xyz_scale")
                        .iter()
                        .all(|v| v.as_f64() == Some(1.0));
                let cd = p.number("center_hole_diameter");
                if automatic
                    && (!p.flag("include_stabilizer_pad")
                        || p.flag("oval_stabilizer_pad")
                        || (cd > 0.0 && cd < 4.8))
                {
                    return Err(GeneratorError::rejected(
                        SPEC.source,
                        Some("switch_3dmodel_filename"),
                        "The bundled Choc V2 model requires the round stabilizer hole and a center drill of at least 4.8 mm. Use a matching model or transform for modified hardware.",
                    ));
                }
                switch = "${KIPRJMOD}/models/boardstudio/koktoh/Choc_V2_Red.step";
                switch_rotation.get_or_insert(if side == "F" {
                    [180.0, 0.0, 0.0]
                } else {
                    [0.0, 180.0, 0.0]
                });
                switch_offset.get_or_insert([0.0, 0.0, -thickness]);
            }
        }
        Ok(Self {
            switch,
            hotswap,
            keycap,
            switch_rotation: switch_rotation.unwrap_or(rotation),
            switch_offset: switch_offset.unwrap_or([0.0, 0.0, -thickness]),
            rotation,
            thickness,
        })
    }

    fn emit_hotswap(&self, w: &mut SexprWriter, p: &RenderContext<'_>) -> Result<()> {
        let rot = p
            .vec3("hotswap_3dmodel_xyz_rotation")?
            .unwrap_or(self.rotation);
        let off = p
            .vec3("hotswap_3dmodel_xyz_offset")?
            .unwrap_or([0.0, 0.0, -self.thickness]);
        let scale = [0, 1, 2].map(|i| p.component("hotswap_3dmodel_xyz_scale", i));
        w.model_kicad(self.hotswap, off, scale, rot);
        Ok(())
    }

    fn emit_switch_and_keycap(&self, w: &mut SexprWriter, p: &RenderContext<'_>) -> Result<()> {
        let rot = p
            .vec3("keycap_3dmodel_xyz_rotation")?
            .unwrap_or(self.rotation);
        let off = p
            .vec3("keycap_3dmodel_xyz_offset")?
            .unwrap_or([0.0, 0.0, -self.thickness - 6.6]);
        let scale = |name| [0, 1, 2].map(|i| p.component(name, i));
        w.model_kicad(
            self.switch,
            self.switch_offset,
            scale("switch_3dmodel_xyz_scale"),
            self.switch_rotation,
        )
        .model_kicad(self.keycap, off, scale("keycap_3dmodel_xyz_scale"), rot);
        Ok(())
    }
}
