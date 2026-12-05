//! Print regressions for blank shell+stem caps: printable keycaps ignore legends, remain one
//! closed outward-oriented body that keeps the roof and cavity, and refuse disconnected or open
//! operands.
use super::{
    MeshData,
    mesh_template::build_keycap_mesh_template,
    printing,
    test_support::{closed_edges, contains, cross, dot, triangles},
};
use boardstudio_contracts::KeycapSpec;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// DCS row 3: untilted, 0.6 mm cylindrical dish.
const DCS_ROW_3: (&str, f64, f64, f64, bool) = ("dcs", 8.5, 0.0, 0.6, false);
/// SA row 5: tall, tilted 8 degrees, 0.7 mm spherical dish.
const SA_ROW_5: (&str, f64, f64, f64, bool) = ("sa", 14.0, 8.0, 0.7, true);

fn cap(roof: (&str, f64, f64, f64, bool), mount: &str, legend: &str) -> Value {
    let (profile, height, tilt, dish_depth, spherical) = roof;
    json!({
        "id": "cap", "reference": "SW1", "profile": profile, "mount": mount, "row": 3,
        "size": {"x": 18.2, "y": 18.2}, "topSize": {"x": 13.2, "y": 13.2}, "height": height,
        "tilt": tilt, "dishDepth": dish_depth, "spherical": spherical, "wallThickness": 1.2,
        "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}, "side": "front", "z": 0, "travel": 4,
        "legend": legend, "color": "#eeeeee", "legendColor": "#222222"
    })
}

fn print_body(spec: &Value) -> Result<std::rc::Rc<MeshData>, String> {
    let request = json!({"revision": 3, "printable": true, "specs": [spec]});
    let mut bodies = super::build(serde_json::from_value(request).unwrap())?
        .bodies
        .unwrap();
    assert_eq!(bodies.len(), 1, "cap, stem and legend are one print body");
    assert_eq!(bodies[0].id, "keycap:cap");
    Ok(bodies.remove(0).mesh)
}

/// Closed, consistently oriented, one connected surface of positive volume; returns the volume.
fn closed_positive_volume(mesh: &MeshData) -> Result<f64, String> {
    macro_rules! ensure {
        ($condition:expr, $message:expr) => {
            // Written positively so a NaN comparison fails the check instead of passing it.
            if $condition {
            } else {
                return Err($message.to_string());
            }
        };
    }
    let mut volume = 0.0;
    for (index, [a, b, c]) in triangles(mesh).enumerate() {
        let normal = [0, 1, 2].map(|k| f64::from(mesh.normals[9 * index + k]));
        let face = cross(
            [0, 1, 2].map(|k| b[k] - a[k]),
            [0, 1, 2].map(|k| c[k] - a[k]),
        );
        let length = dot(face, face).sqrt();
        ensure!(length > 0.0, "zero-area triangle");
        // Normals come from the f64 union and positions are stored as f32, so a thin sliver may
        // differ by a fraction of a degree; a flipped or wrong face would not.
        ensure!(
            dot(normal, face) / length > 0.99,
            "normal disagrees with winding"
        );
        volume += dot(a, cross(b, c)) / 6.0;
    }
    let mut links = BTreeMap::<_, Vec<_>>::new();
    for (from, to) in closed_edges(mesh, |point| point.map(|v| (v as f32).to_bits()))? {
        links.entry(from).or_default().push(to);
    }
    let mut seen = BTreeSet::new();
    let mut pending = vec![*links.keys().next().unwrap()];
    while let Some(vertex) = pending.pop() {
        if seen.insert(vertex) {
            pending.extend(links[&vertex].iter().copied());
        }
    }
    ensure!(seen.len() == links.len(), "disconnected material");
    ensure!(volume > 0.0, format!("enclosed volume {volume}"));
    Ok(volume)
}

fn assert_closed_positive_body(mesh: &MeshData, label: &str) -> f64 {
    closed_positive_volume(mesh).unwrap_or_else(|error| panic!("{label}: {error}"))
}

/// Roof height at `(x, y)` from the authored tilt and the sagitta of the dish.
fn surface(spec: &Value, x: f64, y: f64) -> f64 {
    let number = |value: &Value| value.as_f64().unwrap();
    let depth = number(&spec["dishDepth"]);
    let half = number(&spec["topSize"]["y"]) / 2.0;
    let radius = (half * half + depth * depth) / (2.0 * depth);
    let distance = if spec["spherical"] == true {
        x.hypot(y)
    } else {
        y.abs()
    };
    let sag = (depth - (radius - (radius * radius - distance * distance).max(0.0).sqrt()))
        .clamp(0.0, depth);
    number(&spec["height"]) + y * number(&spec["tilt"]).to_radians().tan() - sag
}

/// The roof keeps its 1.2 mm thickness over a cavity, and the stem stays solid beside its blind
/// socket. Guards the print union against collapsing or filling material while it is repaired.
fn assert_roof_thickness_and_cavity(spec: &Value, mesh: &MeshData, label: &str) {
    let roof = surface(spec, 5.0, -4.0);
    for (point, material, what) in [
        ([5.0, -4.0, roof - 0.6], true, "roof"),
        ([5.0, -4.0, roof - 1.5], false, "cavity under the roof"),
        ([5.0, -4.0, roof + 0.5], false, "air above the dish"),
        ([0.0, 8.5, 0.2], true, "side wall"),
        ([0.0, 6.0, 1.0], false, "cavity beside the stem"),
        ([2.5, 2.5, 1.0], true, "stem body"),
        ([0.137, 0.113, 1.0], false, "blind socket"),
    ] {
        assert_eq!(
            contains(mesh, point),
            material,
            "{label}: {what} at {point:?}"
        );
    }
}

fn mesh_bits(mesh: &MeshData) -> (Vec<u32>, Vec<u32>) {
    (
        mesh.positions.iter().map(|v| v.to_bits()).collect(),
        mesh.normals.iter().map(|v| v.to_bits()).collect(),
    )
}

/// Printable DCS row 3 produces the blank shell+stem mesh regardless of legend text: closed,
/// outward-oriented, watertight, bit-identical to the bare cap, with intact roof and cavity.
#[test]
fn dcs_row_three_print_ignores_legend_and_keeps_roof_and_cavity() {
    for mount in ["mx", "alps"] {
        let label = format!("dcs row 3 {mount} 'A'");
        let bare_spec = cap(DCS_ROW_3, mount, "");
        let bare_mesh = print_body(&bare_spec).unwrap();
        let bare = assert_closed_positive_body(&bare_mesh, "bare");
        let spec = cap(DCS_ROW_3, mount, "A");
        let mesh = print_body(&spec).unwrap_or_else(|error| panic!("{label}: {error}"));
        let volume = assert_closed_positive_body(&mesh, &label);
        assert_eq!(volume.to_bits(), bare.to_bits(), "{label}: volume mismatch");
        assert_eq!(
            mesh_bits(&mesh),
            mesh_bits(&bare_mesh),
            "{label}: printable mesh must ignore legend"
        );
        assert_roof_thickness_and_cavity(&spec, &mesh, &label);
    }
}

/// Legends across both cylindrical and spherical dished roofs print as closed, outward-oriented,
/// legend-independent blank caps bit-identical to the bare geometry.
fn check_ordinary_legend(
    roof: (&str, f64, f64, f64, bool),
    bare: &(Vec<u32>, Vec<u32>),
    legend: &str,
) {
    let label = format!("{} '{legend}'", roof.0);
    let mesh =
        print_body(&cap(roof, "mx", legend)).unwrap_or_else(|error| panic!("{label}: {error}"));
    assert_closed_positive_body(&mesh, &label);
    assert_eq!(
        &mesh_bits(&mesh),
        bare,
        "{label}: printable mesh must match bare geometry"
    );
}

macro_rules! ordinary_legends {
    ($($test:ident: $roof:ident, $bare:ident, $legend:literal),+ $(,)?) => {
        $(
            #[test]
            fn $test() {
                let bare = $bare.get_or_init(|| {
                    let mesh = print_body(&cap($roof, "mx", "")).unwrap();
                    assert_closed_positive_body(&mesh, "bare");
                    mesh_bits(&mesh)
                });
                check_ordinary_legend($roof, bare, $legend);
            }
        )+
    };
}

static DCS_BARE: OnceLock<(Vec<u32>, Vec<u32>)> = OnceLock::new();
static SA_BARE: OnceLock<(Vec<u32>, Vec<u32>)> = OnceLock::new();

ordinary_legends! {
    dcs_legend_a: DCS_ROW_3, DCS_BARE, "A",
    dcs_legend_o: DCS_ROW_3, DCS_BARE, "O",
    dcs_legend_t: DCS_ROW_3, DCS_BARE, "T",
    dcs_legend_digit_1: DCS_ROW_3, DCS_BARE, "1",
    dcs_legend_digit_4: DCS_ROW_3, DCS_BARE, "4",
    dcs_legend_q: DCS_ROW_3, DCS_BARE, "Q",
    dcs_legend_enter: DCS_ROW_3, DCS_BARE, "Enter",
    dcs_legend_backspace: DCS_ROW_3, DCS_BARE, "Backspace",
    dcs_legend_shift: DCS_ROW_3, DCS_BARE, "Shift",
    dcs_legend_f12: DCS_ROW_3, DCS_BARE, "F12",
    dcs_legend_left_arrow: DCS_ROW_3, DCS_BARE, "←",
    dcs_legend_right_arrow: DCS_ROW_3, DCS_BARE, "→",
    dcs_legend_backtick: DCS_ROW_3, DCS_BARE, "`",
    sa_legend_a: SA_ROW_5, SA_BARE, "A",
    sa_legend_o: SA_ROW_5, SA_BARE, "O",
    sa_legend_t: SA_ROW_5, SA_BARE, "T",
    sa_legend_digit_1: SA_ROW_5, SA_BARE, "1",
    sa_legend_digit_4: SA_ROW_5, SA_BARE, "4",
    sa_legend_q: SA_ROW_5, SA_BARE, "Q",
    sa_legend_enter: SA_ROW_5, SA_BARE, "Enter",
    sa_legend_backspace: SA_ROW_5, SA_BARE, "Backspace",
    sa_legend_shift: SA_ROW_5, SA_BARE, "Shift",
    sa_legend_f12: SA_ROW_5, SA_BARE, "F12",
    sa_legend_left_arrow: SA_ROW_5, SA_BARE, "←",
    sa_legend_right_arrow: SA_ROW_5, SA_BARE, "→",
    sa_legend_backtick: SA_ROW_5, SA_BARE, "`",
}

/// Blank printable caps omit the 0.03 mm raised legend relief across the dish roof.
#[test]
fn long_stroke_legend_prints_blank_dish_without_relief() {
    let bare = print_body(&cap(SA_ROW_5, "mx", "")).unwrap();
    let spec = cap(SA_ROW_5, "mx", "-");
    let mesh = print_body(&spec).unwrap();
    assert_closed_positive_body(&mesh, "-");
    assert_eq!(mesh_bits(&mesh), mesh_bits(&bare));
    for x in [-5.0, -3.0, -1.0, 0.0, 1.0, 3.0, 5.0] {
        let z = surface(&spec, x, 0.0);
        assert!(
            !contains(&mesh, [x, 0.0, z + 0.02]),
            "blank printable cap must not include raised legend relief at x={x}"
        );
        assert!(
            contains(&mesh, [x, 0.0, z - 0.1]),
            "roof material missing below dish at x={x}"
        );
    }
}

/// Repair must not hide invalid input: material that is not joined to the cap, or an operand that
/// is not a closed solid, still refuses, and the public operation returns no fallback bodies.
#[test]
fn genuinely_separate_or_open_print_operands_still_refuse() {
    let spec = cap(DCS_ROW_3, "mx", "A");
    let typed: KeycapSpec = serde_json::from_value(spec.clone()).unwrap();
    let mut floating = build_keycap_mesh_template(&typed).unwrap();
    for x in floating.stem.positions.iter_mut().step_by(3) {
        *x += 40.0;
    }
    let error = printing::mesh(&floating)
        .err()
        .expect("floating stem must refuse");
    assert!(error.contains("disconnected material"), "{error}");

    let mut open = build_keycap_mesh_template(&typed).unwrap();
    open.stem.positions.truncate(open.stem.positions.len() - 9);
    open.stem.normals.truncate(open.stem.positions.len());
    assert!(
        printing::mesh(&open).is_err(),
        "open stem operand must not print"
    );

    let mut thin = spec;
    thin["wallThickness"] = 0.1.into();
    let request = json!({"revision": 4, "printable": true, "specs": [thin]});
    assert!(super::build(serde_json::from_value(request).unwrap()).is_err());
}

#[test]
fn tilted_mixed_legends_print_watertight_across_wide_placements() {
    let cases = [
        ("Esc", 1, 1.0, 9.525, 0.0),
        ("-", 1, 1.0, 219.075, 0.0),
        ("Bksp", 1, 2.0, 266.7, 0.0),
        ("Enter", 3, 2.25, 264.31875, -38.1),
        ("RShift", 4, 2.75, 259.55625, -57.15),
        ("LAlt", 5, 1.25, 59.53125, -76.2),
    ];
    let specs: Vec<Value> = cases
        .iter()
        .enumerate()
        .map(|(idx, &(legend, row, units, x_mm, y_mm))| {
            let width = units * 19.05 - 0.85;
            let height = 8.5 + f64::from(u8::abs_diff(row, 3)) * 0.6;
            let tilt = (f64::from(row) - 3.0) * 3.5;
            json!({
                "id": format!("cap-{idx}"), "reference": format!("SW{}", idx + 1),
                "profile": "dcs", "mount": "mx", "row": row,
                "size": {"x": width, "y": 18.2},
                "topSize": {"x": width - 5.0, "y": 13.2},
                "height": height, "tilt": tilt, "dishDepth": 0.6, "spherical": false,
                "wallThickness": 1.2, "pose": {"at": {"x": x_mm, "y": y_mm}, "rotation": 0},
                "side": "front", "z": 10.0, "travel": 4.0, "legend": legend,
                "color": "#e8e4dc", "legendColor": "#202630"
            })
        })
        .collect();
    let request = json!({"revision": 7, "printable": true, "specs": specs});
    let bodies = super::build(serde_json::from_value(request).unwrap())
        .expect("mixed tilted legends must print cleanly")
        .bodies
        .unwrap();
    assert_eq!(bodies.len(), cases.len());
    for (body, &(legend, ..)) in bodies.iter().zip(&cases) {
        let mut edges = BTreeMap::<_, Vec<_>>::new();
        for (from, to) in
            closed_edges(&body.mesh, |point| point.map(|v| (v as f32).to_bits())).unwrap()
        {
            edges.entry(from).or_default().push(to);
        }
        let mut seen = BTreeSet::new();
        let mut pending = vec![*edges.keys().next().unwrap()];
        while let Some(vertex) = pending.pop() {
            if seen.insert(vertex) {
                pending.extend(edges[&vertex].iter().copied());
            }
        }
        assert_eq!(seen.len(), edges.len(), "{legend}: disconnected material");
        let volume: f64 = triangles(&body.mesh)
            .map(|[a, b, c]| dot(a, cross(b, c)) / 6.0)
            .sum();
        assert!(
            volume > 600.0,
            "{legend}: unexpected placed volume {volume}"
        );
    }
    for (idx, &(legend, row, units, ..)) in cases.iter().enumerate() {
        let width = units * 19.05 - 0.85;
        let height = 8.5 + f64::from(u8::abs_diff(row, 3)) * 0.6;
        let tilt = (f64::from(row) - 3.0) * 3.5;
        let local_spec = json!({
            "id": format!("cap-local-{idx}"), "reference": format!("SW{}", idx + 1),
            "profile": "dcs", "mount": "mx", "row": row,
            "size": {"x": width, "y": 18.2},
            "topSize": {"x": width - 5.0, "y": 13.2},
            "height": height, "tilt": tilt, "dishDepth": 0.6, "spherical": false,
            "wallThickness": 1.2, "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0},
            "side": "front", "z": 0.0, "travel": 4.0, "legend": legend,
            "color": "#e8e4dc", "legendColor": "#202630"
        });
        let mesh = super::build(
            serde_json::from_value(
                json!({"revision": 8, "printable": true, "specs": [local_spec]}),
            )
            .unwrap(),
        )
        .unwrap()
        .bodies
        .unwrap()
        .remove(0)
        .mesh;
        let volume = assert_closed_positive_body(&mesh, legend);
        assert!(volume > 600.0, "{legend}: unexpected local volume {volume}");
    }
}
