use super::format::number;
use crate::geometry2d::contour_bounds as bounds;
use crate::model::{
    ArtifactError, ArtifactErrorCode, ArtifactFile, Contour, OutlineExportFormat,
    OutlineExportRequest,
};

fn invalid(message: impl Into<String>) -> ArtifactError {
    ArtifactError::new(ArtifactErrorCode::Validation, message)
}

fn validate(contours: &[Contour]) -> Result<(), ArtifactError> {
    if contours.is_empty() {
        return Err(invalid("No resolved outline"));
    }
    if contours.iter().any(|contour| {
        contour.points.len() < 3
            || contour
                .points
                .iter()
                .any(|point| !point.x.is_finite() || !point.y.is_finite())
    }) {
        return Err(invalid("Invalid resolved contour"));
    }
    Ok(())
}

fn svg(contours: &[Contour]) -> String {
    let (min, max) = bounds(contours);
    let width = number(max.x - min.x);
    let height = number(max.y - min.y);
    let path = contours
        .iter()
        .map(|contour| {
            let first = contour.points[0];
            let mut path = format!("M {} {}", number(first.x), number(-first.y));
            for point in contour.points.iter().skip(1) {
                path.push_str(&format!(" L {} {}", number(point.x), number(-point.y)));
            }
            path.push_str(" Z");
            path
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"{} {} {width} {height}\"><path d=\"{path}\" fill=\"none\" stroke=\"#111\" stroke-width=\"0.1\" fill-rule=\"evenodd\"/></svg>\n",
        number(min.x),
        number(-max.y)
    )
}

fn dxf(contours: &[Contour]) -> String {
    let mut output = String::from(concat!(
        "0\nSECTION\n2\nHEADER\n",
        "9\n$ACADVER\n1\nAC1015\n",
        "9\n$INSUNITS\n70\n4\n",
        "9\n$MEASUREMENT\n70\n1\n",
        "0\nENDSEC\n0\nSECTION\n2\nENTITIES\n",
    ));
    for contour in contours {
        let layer = if contour.hole { "HOLE" } else { "OUTLINE" };
        let count = contour.points.len();
        output.push_str(&format!("0\nLWPOLYLINE\n8\n{layer}\n90\n{count}\n70\n1\n"));
        for point in &contour.points {
            output.push_str(&format!(
                "10\n{}\n20\n{}\n",
                number(point.x),
                number(point.y)
            ));
        }
    }
    output.push_str("0\nENDSEC\n0\nEOF\n");
    output
}

pub fn export_outline(request: OutlineExportRequest) -> Result<ArtifactFile, ArtifactError> {
    validate(&request.contours)?;
    let content = match request.format {
        OutlineExportFormat::Svg => svg(&request.contours),
        OutlineExportFormat::Dxf => dxf(&request.contours),
    };
    Ok(ArtifactFile {
        filename: request.filename,
        content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Vec2;

    fn outline() -> Vec<Contour> {
        vec![Contour {
            points: vec![
                Vec2 { x: 2.0, y: 3.0 },
                Vec2 { x: 7.0, y: 3.0 },
                Vec2 { x: 7.0, y: 9.0 },
            ],
            hole: false,
        }]
    }

    fn board() -> crate::model::Board {
        crate::model::Board {
            id: "b".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        }
    }

    #[test]
    fn svg_and_dxf_preserve_millimetre_coordinates_and_hole_layers() {
        let svg = export_outline(OutlineExportRequest {
            filename: "shape.svg".into(),
            board: board(),
            contours: outline(),
            format: OutlineExportFormat::Svg,
        })
        .unwrap();
        assert!(
            svg.content
                .contains("width=\"5mm\" height=\"6mm\" viewBox=\"2 -9 5 6\"")
        );
        assert!(svg.content.contains("M 2 -3 L 7 -3 L 7 -9 Z"));

        let mut contours = outline();
        contours[0].hole = true;
        let dxf = export_outline(OutlineExportRequest {
            filename: "shape.dxf".into(),
            board: board(),
            contours,
            format: OutlineExportFormat::Dxf,
        })
        .unwrap();
        assert!(dxf.content.contains("$INSUNITS\n70\n4"));
        assert!(dxf.content.contains("$MEASUREMENT\n70\n1"));
        assert!(dxf.content.contains("HOLE"));
        assert!(dxf.content.contains("\n70\n1\n10\n2\n20\n3\n"));
        assert_eq!(
            dxf.content,
            concat!(
                "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n4\n",
                "9\n$MEASUREMENT\n70\n1\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n",
                "0\nLWPOLYLINE\n8\nHOLE\n90\n3\n70\n1\n",
                "10\n2\n20\n3\n10\n7\n20\n3\n10\n7\n20\n9\n0\nENDSEC\n0\nEOF\n",
            )
        );
    }

    #[test]
    fn outline_export_rejects_open_or_nonfinite_geometry() {
        let mut contours = outline();
        contours[0].points.pop();
        assert_eq!(
            export_outline(OutlineExportRequest {
                filename: "shape.svg".into(),
                board: board(),
                contours,
                format: OutlineExportFormat::Svg
            })
            .unwrap_err()
            .code,
            ArtifactErrorCode::Validation
        );
        let mut contours = outline();
        contours[0].points[0].x = f64::NAN;
        assert!(
            export_outline(OutlineExportRequest {
                filename: "shape.dxf".into(),
                board: board(),
                contours,
                format: OutlineExportFormat::Dxf
            })
            .is_err()
        );
    }
}
