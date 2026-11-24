//! Structured KiCad S-expression writer for footprint generators.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
use std::fmt::Write as _;

use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::generators::util::{ModelDefaults, ModelParams, infused_model};
use crate::number::js_number;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StrokeStyle {
    LayerStroke,
    LayerStrokeBare,
    StrokeLayer,
    StrokeLayerDefault,
    KiCad5Width,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drill {
    Circle(f64),
    Oval(f64, f64),
}

pub(crate) struct SexprWriter {
    out: String,
    style: StrokeStyle,
    rot: f64,
    quoted: bool,
}

impl SexprWriter {
    pub fn kicad7(cap: usize, rot: f64) -> Self {
        Self {
            out: String::with_capacity(cap),
            style: StrokeStyle::LayerStroke,
            rot,
            quoted: true,
        }
    }
    pub fn kicad5(cap: usize, rot: f64) -> Self {
        Self {
            out: String::with_capacity(cap),
            style: StrokeStyle::KiCad5Width,
            rot,
            quoted: false,
        }
    }
    pub fn style(&mut self, style: StrokeStyle) -> &mut Self {
        self.style = style;
        self
    }
    pub fn rot(&mut self, rot: f64) -> &mut Self {
        self.rot = rot;
        self
    }
    pub fn finish(self) -> String {
        self.out
    }
    pub fn raw(&mut self, s: &str) -> &mut Self {
        self.out.push_str(s);
        self
    }
    pub fn close(&mut self) -> &mut Self {
        self.out.push(')');
        self
    }
    pub fn atom(&mut self, s: &str) -> &mut Self {
        self.out.push(' ');
        self.out.push_str(s);
        self
    }

    pub fn quoted(&mut self, s: &str) -> &mut Self {
        self.out.push(' ');
        write_quoted(&mut self.out, s);
        self
    }

    pub fn layer_tok(&mut self, layer: &str, quoted: bool) -> &mut Self {
        self.out.push_str(" (layer ");
        if quoted {
            write_quoted(&mut self.out, layer);
        } else {
            self.out.push_str(layer);
        }
        self.close()
    }

    pub fn num(&mut self, v: f64) -> &mut Self {
        self.atom(&js_number(v))
    }
    pub fn pair(&mut self, x: f64, y: f64) -> &mut Self {
        self.num(x).num(y)
    }
    pub fn xyz(&mut self, v: [f64; 3]) -> &mut Self {
        self.raw(" (xyz").num(v[0]).num(v[1]).num(v[2]).close()
    }

    pub fn at(&mut self, xy: [f64; 2], rot: Option<f64>) -> &mut Self {
        self.raw(" (at").pair(xy[0], xy[1]);
        if let Some(r) = rot {
            self.num(r);
        }
        self.close()
    }

    pub fn net(&mut self, net: &NetRef) -> &mut Self {
        let _ = write!(self.out, " {net}");
        self
    }
    pub fn net_opt(&mut self, net: Option<&NetRef>) -> &mut Self {
        if let Some(n) = net {
            self.net(n);
        }
        self
    }

    pub fn fp_head(&mut self, name: &str, layer: &str, p: &RenderContext<'_>) -> &mut Self {
        let q = self.quoted;
        self.raw("\n(footprint")
            .quoted(name)
            .layer_tok(layer, q)
            .atom(&p.at())
    }

    pub fn mod_head(
        &mut self,
        name: &str,
        tedit: &str,
        p: &RenderContext<'_>,
        attr: Option<&str>,
    ) -> &mut Self {
        self.raw("\n(module ")
            .raw(name)
            .layer_tok("F.Cu", false)
            .raw(" (tedit ")
            .raw(tedit)
            .raw(") ")
            .raw(&p.at());
        if let Some(a) = attr {
            self.raw(" (attr ").raw(a).close();
        }
        self
    }

    pub fn ref_prop(
        &mut self,
        p: &RenderContext<'_>,
        xy: [f64; 2],
        rot: Option<f64>,
        layer: &str,
    ) -> &mut Self {
        let q = self.quoted;
        self.raw("\n  (property \"Reference\"")
            .quoted(p.reference())
            .at(xy, rot)
            .layer_tok(layer, q);
        self.write_effects([1.0, 1.0, 0.15], None);
        self.close()
    }

    pub fn ref_text(
        &mut self,
        p: &RenderContext<'_>,
        xy: [f64; 2],
        rot: Option<f64>,
        layer: &str,
    ) -> &mut Self {
        self.text("reference", p.reference(), xy, rot, layer, None)
    }

    pub fn text(
        &mut self,
        kind: &str,
        txt: &str,
        xy: [f64; 2],
        rot: Option<f64>,
        layer: &str,
        justify: Option<&str>,
    ) -> &mut Self {
        self.text_ex(
            kind,
            txt,
            true,
            (xy, rot),
            layer,
            [1.0, 1.0, 0.15],
            (justify, false),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_ex(
        &mut self,
        kind: &str,
        txt: &str,
        quoted_txt: bool,
        at: ([f64; 2], Option<f64>),
        layer: &str,
        font: [f64; 3],
        opts: (Option<&str>, bool),
    ) -> &mut Self {
        self.raw("\n  (fp_text ").raw(kind);
        if quoted_txt {
            self.quoted(txt);
        } else {
            self.atom(txt);
        }
        self.at(at.0, at.1);
        if opts.1 {
            self.raw(" (unlocked yes)");
        }
        self.layer_tok(layer, self.quoted);
        self.write_effects(font, opts.0);
        self.close()
    }

    fn write_effects(&mut self, font: [f64; 3], justify: Option<&str>) {
        self.raw(" (effects (font (size")
            .pair(font[0], font[1])
            .raw(") (thickness")
            .num(font[2])
            .raw("))");
        if let Some(j) = justify {
            self.raw(" (justify ").raw(j).close();
        }
        self.close();
    }

    fn write_style_attrs_raw(&mut self, layer: &str, w_raw: &str, fill: Option<&str>) {
        let write_stroke = |s: &mut Self, kind: &str| {
            s.raw(" (stroke (width ")
                .raw(w_raw)
                .raw(") (type ")
                .raw(kind)
                .raw("))");
        };
        let write_fill = |s: &mut Self| {
            if let Some(f) = fill {
                s.raw(" (fill ").raw(f).close();
            }
        };
        match self.style {
            StrokeStyle::LayerStroke => {
                self.layer_tok(layer, true);
                write_stroke(self, "solid");
                write_fill(self);
            }
            StrokeStyle::LayerStrokeBare => {
                self.layer_tok(layer, false);
                write_stroke(self, "solid");
                write_fill(self);
            }
            StrokeStyle::StrokeLayer => {
                write_stroke(self, "solid");
                write_fill(self);
                self.layer_tok(layer, true);
            }
            StrokeStyle::StrokeLayerDefault => {
                write_stroke(self, "default");
                write_fill(self);
                self.layer_tok(layer, true);
            }
            StrokeStyle::KiCad5Width => {
                self.layer_tok(layer, false)
                    .raw(" (width ")
                    .raw(w_raw)
                    .close();
                write_fill(self);
            }
        }
    }

    fn push_tok(&mut self, tok: &str, mirror_x: bool) {
        if !mirror_x || tok == "0" || tok == "0.0" {
            self.atom(tok);
        } else if let Some(rest) = tok.strip_prefix('-') {
            self.atom(rest);
        } else {
            self.out.push_str(" -");
            self.out.push_str(tok);
        }
    }

    pub fn draw(&mut self, layer: &str, w: &str, spec: &str) -> &mut Self {
        self.draw_inner(layer, w, spec, false)
    }
    pub fn draw_mx(&mut self, layer: &str, w: &str, spec: &str) -> &mut Self {
        self.draw_inner(layer, w, spec, true)
    }

    fn draw_inner(&mut self, layer: &str, w: &str, spec: &str, mx: bool) -> &mut Self {
        let (mut cur_l, mut cur_w) = (layer, w);
        let mut t: Vec<&str> = Vec::with_capacity(16);
        for chunk in spec.split(';') {
            t.clear();
            t.extend(chunk.split_whitespace());
            if t.is_empty() {
                continue;
            }
            if let Some(next_l) = t[0].strip_prefix('@')
                && t.len() >= 2
            {
                cur_l = next_l;
                cur_w = t[1];
                continue;
            }
            match t[0] {
                "A" if t.len() == 7 => {
                    self.raw("\n  (fp_arc (start");
                    self.push_tok(t[1], mx);
                    self.atom(t[2]);
                    self.raw(") (mid");
                    self.push_tok(t[3], mx);
                    self.atom(t[4]);
                    self.raw(") (end");
                    self.push_tok(t[5], mx);
                    self.atom(t[6]);
                    self.close();
                    self.write_style_attrs_raw(cur_l, cur_w, None);
                    self.close();
                }
                "K" if t.len() == 6 => {
                    self.raw("\n  (fp_arc (start");
                    self.push_tok(t[1], mx);
                    self.atom(t[2]);
                    self.raw(") (end");
                    self.push_tok(t[3], mx);
                    self.atom(t[4]);
                    self.raw(") (angle");
                    self.push_tok(t[5], mx);
                    self.close();
                    self.write_style_attrs_raw(cur_l, cur_w, None);
                    self.close();
                }
                c @ ("C" | "CN") if t.len() == 5 => {
                    self.raw("\n  (fp_circle (center");
                    self.push_tok(t[1], mx);
                    self.atom(t[2]);
                    self.raw(") (end");
                    self.push_tok(t[3], mx);
                    self.atom(t[4]);
                    self.close();
                    self.write_style_attrs_raw(cur_l, cur_w, (c == "CN").then_some("none"));
                    self.close();
                }
                r @ ("R" | "RN" | "RS") if t.len() == 5 => {
                    self.raw("\n  (fp_rect (start");
                    self.push_tok(t[1], mx);
                    self.atom(t[2]);
                    self.raw(") (end");
                    self.push_tok(t[3], mx);
                    self.atom(t[4]);
                    self.close();
                    let fill = match r {
                        "RN" => Some("none"),
                        "RS" => Some("solid"),
                        _ => None,
                    };
                    self.write_style_attrs_raw(cur_l, cur_w, fill);
                    self.close();
                }
                p @ ("P" | "PS" | "PN") if t.len() >= 5 => {
                    self.raw("\n  (fp_poly (pts");
                    for pair in t[1..].as_chunks::<2>().0 {
                        self.raw(" (xy");
                        self.push_tok(pair[0], mx);
                        self.atom(pair[1]);
                        self.close();
                    }
                    self.close();
                    let fill = match p {
                        "PS" => Some("solid"),
                        "PN" => Some("none"),
                        _ => None,
                    };
                    self.write_style_attrs_raw(cur_l, cur_w, fill);
                    self.close();
                }
                _ if t.len() == 4 => {
                    self.raw("\n  (fp_line (start");
                    self.push_tok(t[0], mx);
                    self.atom(t[1]);
                    self.raw(") (end");
                    self.push_tok(t[2], mx);
                    self.atom(t[3]);
                    self.close();
                    self.write_style_attrs_raw(cur_l, cur_w, None);
                    self.close();
                }
                _ => {}
            }
        }
        self
    }

    pub fn line(&mut self, pts: [f64; 4], layer: &str, w: f64) -> &mut Self {
        self.raw("\n  (fp_line (start")
            .pair(pts[0], pts[1])
            .raw(") (end")
            .pair(pts[2], pts[3])
            .close();
        self.write_style_attrs_raw(layer, &js_number(w), None);
        self.close()
    }

    pub fn rect(&mut self, pts: [f64; 4], layer: &str, w: f64, fill: Option<&str>) -> &mut Self {
        self.raw("\n  (fp_rect (start")
            .pair(pts[0], pts[1])
            .raw(") (end")
            .pair(pts[2], pts[3])
            .close();
        self.write_style_attrs_raw(layer, &js_number(w), fill);
        self.close()
    }

    pub fn circle(
        &mut self,
        c: [f64; 2],
        e: [f64; 2],
        layer: &str,
        w: f64,
        fill: Option<&str>,
    ) -> &mut Self {
        self.raw("\n  (fp_circle (center")
            .pair(c[0], c[1])
            .raw(") (end")
            .pair(e[0], e[1])
            .close();
        self.write_style_attrs_raw(layer, &js_number(w), fill);
        self.close()
    }

    fn pad_head(
        &mut self,
        name: &str,
        kind: &str,
        shape: &str,
        xy: [f64; 2],
        rot: Option<f64>,
        sz: [f64; 2],
    ) {
        self.raw("\n  (pad");
        if self.quoted || name.is_empty() {
            self.quoted(name);
        } else {
            self.atom(name);
        }
        self.atom(kind)
            .atom(shape)
            .at(xy, rot)
            .raw(" (size")
            .pair(sz[0], sz[1])
            .close();
    }

    fn default_tht_layers(&self) -> &'static str {
        if self.quoted {
            "\"*.Cu\" \"*.Mask\""
        } else {
            "*.Cu *.Mask"
        }
    }

    pub fn smd(
        &mut self,
        name: &str,
        xy: [f64; 2],
        sz: [f64; 2],
        layers: &str,
        net: Option<&NetRef>,
    ) -> &mut Self {
        self.pad_head(name, "smd", "rect", xy, Some(self.rot), sz);
        self.raw(" (layers ")
            .raw(layers)
            .close()
            .net_opt(net)
            .close()
    }

    pub fn smd_r(
        &mut self,
        name: &str,
        xy: [f64; 2],
        sz: [f64; 2],
        layers: &str,
        rr: f64,
        net: Option<&NetRef>,
    ) -> &mut Self {
        self.pad_head(name, "smd", "roundrect", xy, Some(self.rot), sz);
        self.raw(" (layers ")
            .raw(layers)
            .raw(") (roundrect_rratio")
            .num(rr)
            .close()
            .net_opt(net)
            .close()
    }

    pub fn smd_chamfer(
        &mut self,
        name: &str,
        xy: [f64; 2],
        sz: [f64; 2],
        layers: &str,
        cr: f64,
        corner_net: (&str, Option<&NetRef>),
    ) -> &mut Self {
        self.pad_head(name, "smd", "roundrect", xy, Some(self.rot), sz);
        self.raw(" (layers ")
            .raw(layers)
            .raw(") (roundrect_rratio 0) (chamfer_ratio")
            .num(cr)
            .raw(") (chamfer ")
            .raw(corner_net.0)
            .close()
            .net_opt(corner_net.1)
            .close()
    }

    pub fn tht(
        &mut self,
        name: &str,
        shape: &str,
        xy: [f64; 2],
        sz: [f64; 2],
        drill: Drill,
        net: Option<&NetRef>,
    ) -> &mut Self {
        self.tht_at(
            name,
            shape,
            (xy, Some(self.rot)),
            sz,
            drill,
            (self.default_tht_layers(), net),
        )
    }

    pub fn tht_at(
        &mut self,
        name: &str,
        shape: &str,
        at: ([f64; 2], Option<f64>),
        sz: [f64; 2],
        drill: Drill,
        layer_net: (&str, Option<&NetRef>),
    ) -> &mut Self {
        self.pad_head(name, "thru_hole", shape, at.0, at.1, sz);
        self.write_drill(drill);
        self.raw(" (layers ")
            .raw(layer_net.0)
            .close()
            .net_opt(layer_net.1)
            .close()
    }

    pub fn npth(&mut self, shape: &str, xy: [f64; 2], sz: [f64; 2], drill: Drill) -> &mut Self {
        self.npth_layers(shape, xy, sz, drill, self.default_tht_layers())
    }

    pub fn npth_layers(
        &mut self,
        shape: &str,
        xy: [f64; 2],
        sz: [f64; 2],
        drill: Drill,
        layers: &str,
    ) -> &mut Self {
        self.pad_head("", "np_thru_hole", shape, xy, Some(self.rot), sz);
        self.write_drill(drill);
        self.raw(" (layers ").raw(layers).raw("))")
    }

    pub fn pad_raw_x(
        &mut self,
        name: &str,
        kind: &str,
        shape: &str,
        xr_y: (&str, f64),
        sz: [f64; 2],
        ex: (&str, Option<f64>, Option<&NetRef>),
    ) -> &mut Self {
        let rot = self.rot;
        self.raw("\n  (pad")
            .quoted(name)
            .atom(kind)
            .atom(shape)
            .raw(" (at ")
            .raw(xr_y.0)
            .num(xr_y.1)
            .num(rot)
            .raw(") (size")
            .pair(sz[0], sz[1])
            .close();
        if let Some(d) = ex.1 {
            self.raw(" (drill").num(d).close();
        }
        self.raw(" (layers ")
            .raw(ex.0)
            .close()
            .net_opt(ex.2)
            .close()
    }

    fn write_drill(&mut self, drill: Drill) {
        match drill {
            Drill::Circle(d) => {
                self.raw(" (drill").num(d).close();
            }
            Drill::Oval(dx, dy) => {
                self.raw(" (drill oval").pair(dx, dy).close();
            }
        }
    }

    pub fn seg(
        &mut self,
        p: &RenderContext<'_>,
        a: [f64; 2],
        b: [f64; 2],
        w: f64,
        layer_lock: (&str, Option<bool>),
        net: u32,
    ) -> &mut Self {
        self.raw("\n  (segment (start ")
            .raw(&p.eaxy(a[0], a[1]))
            .raw(") (end ")
            .raw(&p.eaxy(b[0], b[1]))
            .raw(") (width")
            .num(w)
            .close();
        if let Some(l) = layer_lock.1 {
            self.raw(if l { " (locked yes)" } else { " (locked no)" });
        }
        self.layer_tok(layer_lock.0, self.quoted);
        let _ = write!(self.out, " (net {net}))");
        self
    }

    pub fn via(
        &mut self,
        p: &RenderContext<'_>,
        at: [f64; 2],
        sz: [f64; 2],
        locked: Option<bool>,
        net: u32,
    ) -> &mut Self {
        self.raw("\n  (via (at ")
            .raw(&p.eaxy(at[0], at[1]))
            .raw(") (size")
            .num(sz[0])
            .raw(") (drill")
            .num(sz[1])
            .raw(") (layers \"F.Cu\" \"B.Cu\")");
        if let Some(l) = locked {
            self.raw(if l { " (locked yes)" } else { " (locked no)" });
        }
        let _ = write!(self.out, " (net {net}))");
        self
    }

    fn write_model_body(
        &mut self,
        filename: &str,
        off: [f64; 3],
        rot: [f64; 3],
        scale: Option<[f64; 3]>,
        scale_raw: &str,
    ) -> &mut Self {
        if filename.is_empty() {
            return self;
        }
        self.raw("\n  (model")
            .quoted(filename)
            .raw("\n    (offset")
            .xyz(off)
            .close();
        if let Some(s) = scale {
            self.raw("\n    (scale").xyz(s).close();
        } else {
            self.raw("\n    (scale (xyz ").raw(scale_raw).raw("))");
        }
        self.raw("\n    (rotate").xyz(rot).raw("\n  ))")
    }

    pub fn model_kicad(
        &mut self,
        f: &str,
        off: [f64; 3],
        scale: [f64; 3],
        rot: [f64; 3],
    ) -> &mut Self {
        self.write_model_body(f, off, rot, Some(scale), "")
    }
    pub fn model_p(
        &mut self,
        p: &RenderContext<'_>,
        pfx: &str,
        off: [f64; 3],
        rot: [f64; 3],
    ) -> &mut Self {
        let s = [0, 1, 2].map(|i| p.component(&format!("{pfx}_3dmodel_xyz_scale"), i));
        self.write_model_body(
            p.text(&format!("{pfx}_3dmodel_filename")),
            off,
            rot,
            Some(s),
            "",
        )
    }
    pub fn model_scale_str(
        &mut self,
        f: &str,
        off: [f64; 3],
        scale_raw: &str,
        rot: [f64; 3],
    ) -> &mut Self {
        self.write_model_body(f, off, rot, None, scale_raw)
    }
    pub fn model_inf(
        &mut self,
        p: &RenderContext<'_>,
        pfx: &str,
        side_param: &str,
        defaults: ModelDefaults,
    ) -> Result<&mut Self> {
        self.out.push_str(&infused_model(
            p,
            ModelParams {
                filename: &format!("{pfx}_3dmodel_filename"),
                scale: &format!("{pfx}_3dmodel_xyz_scale"),
                rotation: &format!("{pfx}_3dmodel_xyz_rotation"),
                offset: &format!("{pfx}_3dmodel_xyz_offset"),
                side: side_param,
            },
            defaults,
        )?);
        Ok(self)
    }
}

pub(crate) fn write_quoted(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Side-qualified KiCad layer name (`"F.<suffix>"` / `"B.<suffix>"`) without heap allocation.
pub(crate) fn side_layer(side: &str, suffix: &str) -> &'static str {
    match (side, suffix) {
        ("B", "Cu") => "B.Cu",
        (_, "Cu") => "F.Cu",
        ("B", "SilkS") => "B.SilkS",
        (_, "SilkS") => "F.SilkS",
        ("B", "Fab") => "B.Fab",
        (_, "Fab") => "F.Fab",
        ("B", "CrtYd") => "B.CrtYd",
        (_, "CrtYd") => "F.CrtYd",
        ("B", "Paste") => "B.Paste",
        (_, "Paste") => "F.Paste",
        ("B", "Mask") => "B.Mask",
        _ => "F.Mask",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::parse_forms;

    #[test]
    fn write_quoted_matches_serde_json() {
        for s in [
            "",
            "simple",
            "a\"b\\c",
            "tabs\tand\nlines\r\x08\x0c\x00\x1f",
            "del\x7f-utf8-μ",
        ] {
            let mut buf = String::new();
            write_quoted(&mut buf, s);
            assert_eq!(buf, serde_json::to_string(s).unwrap());
        }
    }

    #[test]
    fn draw_and_styles_parse_cleanly() {
        let mut w = SexprWriter::kicad7(512, 90.0);
        w.raw("(footprint").quoted("test")
            .draw("F.SilkS", "0.12", "0 1 2 -3.5; A 1 2 3 4 5 6; K 0 0 1 1 90; CN 0 0 1 0; RN -1 -2 1 2; PS 0 0 1 0 1 1; @F.Fab 0.1; -1 0 1 0")
            .style(StrokeStyle::StrokeLayer).draw_mx("B.SilkS", "0.15", "1 2 3 4; P 0 0 1 0 1 1")
            .tht("1", "oval", [0.0, 0.0], [1.2, 1.8], Drill::Oval(0.7, 1.0), None)
            .model_kicad("${KIPRJMOD}/m.step", [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.0, 0.0, 180.0])
            .close();
        assert_eq!(parse_forms(&w.finish()).unwrap().len(), 1);
    }
}
