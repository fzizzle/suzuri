use super::init_test;
use crate::frames_page::{
    Between, Color, Command, Diagram, DiagramPainter, DiagramState, DiagramStore, Kind, Mark,
    ShownPage, Surroundings, Unusable, height_at, note_colors, read_diagram, shapes_at,
};
use gpui::{
    Bounds, Entity, Hsla, Pixels, TestAppContext, VisualTestContext, font, point, px, rgb, size,
};
use project::{FakeFs, Fs as _};
use serde_json::json;
use std::{path::Path, sync::Arc, time::Duration};
use util::path;

const PAPER: &str = r##"<rect width="200" height="100" fill="#fafafa"/>"##;

pub(super) fn svg(content: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">{content}</svg>"#)
}

pub(super) fn page(frames: serde_json::Value) -> String {
    // As it stands in a page: no `<` that could end the script.
    let json = frames.to_string().replace('<', "\\u003c");
    format!(
        "<!DOCTYPE html><html><head><title>A page</title></head><body>\
         <script id=\"frames\" type=\"application/json\">{json}</script>\
         <script>document.title = 'never run'</script></body></html>"
    )
}

/// A page whose settings are 0, 1, 2 and so on, each with one of the drawings.
pub(super) fn page_of(drawings: &[&str]) -> String {
    let svgs = drawings
        .iter()
        .map(|content| svg(content))
        .collect::<Vec<_>>();
    let values = (0..svgs.len()).collect::<Vec<_>>();
    page(json!({"label": "a", "values": values, "start": 0, "unit": "", "svgs": svgs}))
}

#[track_caller]
fn diagram(drawings: &[&str]) -> Diagram {
    read_diagram(page_of(drawings).as_bytes()).expect("the page has a diagram")
}

/// The diagram of two settings that both show `content`.
#[track_caller]
fn still(content: &str) -> Diagram {
    diagram(&[content, content])
}

#[track_caller]
fn refused(content: &str) -> String {
    refused_page(&page_of(&[PAPER, content]))
}

#[track_caller]
fn refused_page(page: &str) -> String {
    match read_diagram(page.as_bytes()) {
        Err(Unusable::Refused(reason)) => reason.to_string(),
        Err(other) => panic!("refused for another reason: {other}"),
        Ok(_) => panic!("the page was accepted"),
    }
}

#[track_caller]
fn assert_near(actual: &[f32], expected: &[f32]) {
    let is_near = actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (actual - expected).abs() < 1e-3);
    assert!(is_near, "{actual:?} is not {expected:?}");
}

/// The only shape of a drawing, with its commands and numbers.
#[track_caller]
fn only_path(content: &str) -> (Vec<Command>, Vec<f32>) {
    let diagram = still(content);
    let shape = diagram.shapes(0).next().expect("a shape");
    (
        diagram.commands(shape).to_vec(),
        diagram.numbers(shape).to_vec(),
    )
}

#[track_caller]
fn path_of(data: &str) -> (Vec<Command>, Vec<f32>) {
    only_path(&format!(r##"<path d="{data}" stroke="#123456"/>"##))
}

/// What stands where, for a place on the slider.
fn drawn_at(diagram: &Diagram, position: f32) -> Vec<(String, Vec<f32>)> {
    shapes_at(diagram, Between::at(diagram, position))
        .into_iter()
        .map(|(shape, numbers)| {
            let name = match shape.kind {
                Kind::Rectangle => "rectangle".to_string(),
                Kind::Ellipse => "ellipse".to_string(),
                Kind::Path(_) => "path".to_string(),
                Kind::Text(_) | Kind::MoreText(_) => {
                    diagram.text(shape).expect("its text").to_string()
                }
            };
            (name, numbers.to_vec())
        })
        .collect()
}

#[test]
fn a_good_page_is_read() {
    let drawing = |x: u32, value: &str| {
        svg(&format!(
            r##"<title>Load</title><desc>It moves</desc>{PAPER}
            <g stroke="#223344" stroke-width="2" stroke-linecap="round" stroke-dasharray="6 6">
              <line x1="0" y1="50" x2="200" y2="50"/>
            </g>
            <circle cx="{x}" cy="50" r="4" fill="#3366cc"/>
            <text x="{x}" y="30" text-anchor="middle" font-weight="600" font-size="12"
                fill="#223344">a = {value} m</text>"##
        ))
    };
    let page = page(json!({
        "label": "a", "values": [0.0, 1.5, 3.0], "start": 1, "unit": "m",
        "svgs": [drawing(10, "0"), drawing(50, "1.5"), drawing(90, "3")], "accent": "#3366cc",
    }));
    let diagram = read_diagram(page.as_bytes()).expect("the page has a diagram");

    assert_eq!(diagram.setting_count(), 3);
    assert_eq!(diagram.start, 1);
    assert_eq!(diagram.values.join(", "), "0 m, 1.5 m, 3 m");
    assert_eq!(diagram.caption(1), "a = 1.5 m");
    assert!(diagram.says_setting);
    assert_eq!(diagram.setting_with_value("3 m"), Some(2));
    assert_eq!(diagram.setting_with_value("4 m"), None);
    assert_eq!(diagram.paper, Color(0xfafafa));
    assert_eq!(height_at(&diagram, px(400.)), px(200.));
    assert_eq!(
        drawn_at(&diagram, 1.),
        [
            ("path".to_string(), vec![0., 50., 200., 50.]),
            ("ellipse".to_string(), vec![50., 50., 4., 4.]),
            ("a = 1.5 m".to_string(), vec![50., 30.]),
        ]
    );
    let line = diagram.shapes(0).next().expect("the line");
    let stroke = diagram
        .paint(line)
        .and_then(|paint| paint.stroke.as_ref())
        .expect("its stroke");
    assert_eq!((stroke.width, &*stroke.dashes), (2., &[6., 6.][..]));
}

#[test]
fn drawings_in_parts_are_put_together() {
    let frames = |frames: serde_json::Value| {
        page(json!({
            "label": "a", "values": [0, 1], "start": 0, "unit": "",
            "parts": [
                "<svg viewBox=\"0 0 200 100\">",
                "<circle cx=\"10\" cy=\"5\" r=\"4\"/>",
                "<circle cx=\"20\" cy=\"5\" r=\"4\"/>",
                "</svg>",
            ],
            "frames": frames,
        }))
    };
    let diagram = read_diagram(frames(json!([[0, 1, 3], [0, 1, 2, 3]])).as_bytes())
        .expect("the page has a diagram");
    assert_eq!(diagram.shapes(0).count(), 1);
    assert_eq!(diagram.shapes(1).count(), 2);
    assert_eq!(diagram.distinct_shape_count(), 2);

    let reason = refused_page(&frames(json!([[0, 1, 3], [0, 4, 3]])));
    assert!(reason.contains("part 4"), "{reason}");
}

#[test]
fn parts_cannot_unfold_into_a_huge_page() {
    let mut parts = vec![
        "<svg viewBox=\"0 0 9 9\">".to_string(),
        "</svg>".to_string(),
    ];
    parts.push(format!("<desc>{}</desc>", "x".repeat(1_000_000)));
    let page = page(json!({
        "label": "a", "values": [0, 1], "start": 0, "parts": parts,
        "frames": [[0, 2, 2, 2, 1], [0, 2, 2, 1]],
    }));
    assert!(page.len() < 2_000_000);
    let reason = refused_page(&page);
    assert!(reason.contains("larger than 4 MB"), "{reason}");
}

#[test]
fn only_the_script_with_the_frames_counts() {
    let good = page_of(&[PAPER, PAPER]);
    let decoys = "<!-- <script id=\"frames\">{}</script> -->\
        <style>a::before { content: '<script id=\"frames\">{}' }</style>\
        <script>const a = '<script id=\"frames\">{}';</script>\
        <SCRIPT data-id='frames' id=other>{}</SCRIPT>";
    assert!(read_diagram(format!("{decoys}{good}").as_bytes()).is_ok());
    let unquoted = good.replace("id=\"frames\"", "async ID = frames");
    assert!(read_diagram(unquoted.as_bytes()).is_ok());

    for page in [
        decoys,
        "",
        "<p id=\"frames\">",
        "<script id=\"frames\">{}",
        "<script",
    ] {
        assert_eq!(
            read_diagram(page.as_bytes()).err(),
            Some(Unusable::NoFrames),
            "{page}"
        );
    }
}

#[test]
fn data_that_does_not_fit_is_refused() {
    let two = json!([svg(PAPER), svg(PAPER)]);
    for (frames, expected) in [
        (json!({"values": [1, 2], "svgs": two, "start": 2}), "starts"),
        (json!({"values": [1], "svgs": two}), "1 values"),
        (json!({"values": [1, 2]}), "no drawings"),
        (json!({"values": [1], "svgs": [svg(PAPER)]}), "two settings"),
        (json!({"values": [1, 2], "svgs": "no"}), "cannot be read"),
        (
            json!({"values": [1, 2], "svgs": ["<svg", "x"]}),
            "cannot be read",
        ),
        (
            json!({"values": [1, 2], "svgs": ["<p/>", "<p/>"]}),
            "not an SVG",
        ),
        (
            json!({"values": [1, 2], "svgs": ["<svg/>", "<svg/>"]}),
            "viewBox",
        ),
        (json!([1, 2]), "cannot be read"),
    ] {
        let reason = refused_page(&page(frames));
        assert!(reason.contains(expected), "{reason:?} is not {expected:?}");
    }
    let cut_off = page_of(&[PAPER, PAPER]).replace("]}</script>", "</script>");
    assert!(refused_page(&cut_off).contains("cannot be read"));
}

#[test]
fn the_drawings_share_one_canvas() {
    let wider = svg(PAPER).replace("0 0 200", "0 0 201");
    let page = page(json!({"values": [1, 2], "svgs": [svg(PAPER), wider]}));
    let reason = refused_page(&page);
    assert!(reason.contains("same canvas"), "{reason}");
}

#[test]
fn a_page_beyond_the_limits_is_refused() {
    let page = page_of(&[PAPER, PAPER]) + &" ".repeat(4 * 1024 * 1024);
    assert_eq!(
        read_diagram(page.as_bytes()).err(),
        Some(Unusable::TooLarge)
    );

    assert_eq!(diagram(&[PAPER; 200]).setting_count(), 200);
    assert!(refused_page(&page_of(&[PAPER; 201])).contains("201 settings"));

    let shape = "<circle r=\"1\"/>";
    assert!(refused(&shape.repeat(2_001)).contains("2000 shapes"));
    assert_eq!(still(&shape.repeat(2_000)).shapes(0).count(), 2_000);

    let points = "1 2 ".repeat(10_001);
    assert!(refused(&format!("<polygon points=\"{points}\"/>")).contains("20000 numbers"));
    let letters = "x".repeat(20_001);
    assert!(refused(&format!("<text>{letters}</text>")).contains("20000 numbers"));
    // A line that would come to a hundred thousand dashes.
    let dashes = "<path d=\"M0 0H1000\" stroke=\"red\" stroke-dasharray=\"0.01\"/>";
    assert!(refused(dashes).contains("20000 numbers"));

    let groups = "<g>".repeat(40) + &"</g>".repeat(40);
    assert!(refused(&groups).contains("too deep"));
    assert!(refused("<circle cx=\"1e9\" r=\"1\"/>").contains("not a usable number"));
}

/// A page of two settings with the same drawing.
fn page_with(svg: String) -> String {
    page(json!({"values": [1, 2], "svgs": [svg, svg]}))
}

#[test]
fn a_canvas_of_no_usable_size_is_refused() {
    let on_canvas =
        |width: &str, height: &str| page_with(format!("<svg viewBox=\"0 0 {width} {height}\"/>"));
    for (width, height) in [
        ("0", "100"),
        ("-5", "5"),
        ("1e-30", "100"),
        ("100", "0.5"),
        ("0.01", "10000"),
        ("10", "1000"),
        ("1000", "10"),
        ("20000", "10000"),
    ] {
        let reason = refused_page(&on_canvas(width, height));
        assert!(reason.contains("canvas"), "{width} by {height}: {reason}");
    }
    for (width, height) in [("1", "1"), ("10", "200"), ("10000", "500")] {
        let diagram = read_diagram(on_canvas(width, height).as_bytes());
        assert!(diagram.is_ok(), "{width} by {height}");
    }
}

#[test]
fn a_transform_does_not_lead_past_the_limits() {
    let deep = |content: &str| {
        let open = "<g transform=\"scale(100000)\">";
        refused(&format!("{}{content}{}", open.repeat(4), "</g>".repeat(4)))
    };
    for content in [
        "<circle r=\"100000\"/>",
        "<circle r=\"10\" cx=\"1\"/>",
        "<rect width=\"9\" height=\"9\"/>",
        "<path d=\"M0 0A9 9 0 0 1 9 9\"/>",
        "<path d=\"M0 0H0\" stroke=\"red\" stroke-width=\"9\"/>",
        "<text x=\"9\" font-size=\"0\">a</text>",
    ] {
        let reason = deep(content);
        assert!(reason.contains("too far"), "{content}: {reason}");
    }
}

#[test]
fn letters_larger_than_the_drawing_are_refused() {
    for content in [
        "<text font-size=\"10000\">M</text>",
        "<text font-size=\"100\" transform=\"scale(100)\">M</text>",
        // Each would do, but not all of them.
        &"<text font-size=\"100\">MMMM</text>".repeat(11),
    ] {
        let reason = refused(content);
        assert!(reason.contains("letters"), "{content}: {reason}");
    }
    let label = "<text font-size=\"100\">MMMM</text><text>and a line in the usual size</text>";
    assert_eq!(still(label).shapes(0).count(), 2);
}

#[test]
fn dashes_are_limited() {
    let line = |dashes: &str| {
        format!("<path d=\"M0 0H100\" stroke=\"red\" stroke-dasharray=\"{dashes}\"/>")
    };
    assert!(refused(&line(&"5 ".repeat(17))).contains("dash"));
    assert_eq!(still(&line(&"5 ".repeat(16))).shapes(0).count(), 1);
    // So many that their number does not fit into a number.
    assert!(refused(&line("1e-40 1e-40")).contains("20000 numbers"));
}

#[test]
fn a_label_or_a_value_is_no_more_than_a_line() {
    let frames = |label: usize, unit: usize, value: usize| {
        page(json!({
            "label": "a".repeat(label), "unit": "b".repeat(unit),
            "values": ["c", "d".repeat(value)], "svgs": [svg(PAPER), svg(PAPER)],
        }))
    };
    assert!(read_diagram(frames(100, 100, 100).as_bytes()).is_ok());
    for (label, unit, value) in [(101, 1, 1), (1, 101, 1), (1, 1, 101)] {
        let reason = refused_page(&frames(label, unit, value));
        assert!(reason.contains("too long"), "{reason}");
    }
}

#[test]
fn colors_are_limited() {
    let shapes = |shape: &str| {
        (0..1_001)
            .map(|color| shape.replace("COLOR", &format!("#{color:06x}")))
            .collect::<String>()
    };
    assert!(refused(&shapes("<circle r=\"1\" fill=\"COLOR\"/>")).contains("too many"));
    // Those of shapes that are not there do not count.
    let empty = still(&shapes("<path d=\"\" fill=\"COLOR\"/>"));
    assert_eq!(empty.colors.len(), 0);
}

#[test]
fn what_takes_long_to_read_is_refused_before() {
    let attributes = (0..60)
        .map(|index| format!(" aria-a{index}=\"1\""))
        .collect::<String>();
    assert!(refused(&format!("<g{attributes}/>")).contains("attributes"));

    let namespaces = (0..101)
        .map(|index| format!("<g xmlns:a{index}=\"b\"/>"))
        .collect::<String>();
    assert!(refused(&namespaces).contains("namespaces"));

    let nested = "<title>".repeat(100) + &"</title>".repeat(100);
    assert!(refused(&nested).contains("too deep"));

    // Neither a comment nor what stands in quotes is an element.
    let harmless = format!(
        "<!-- <{0} --><title aria-label=\"{0}\">=<![CDATA[<{0}]]></title><g/>",
        "g> ' xmlns:a=".repeat(200)
    );
    assert_eq!(still(&harmless).shapes(0).count(), 0);
}

#[test]
fn the_reason_is_short() {
    let reason = refused(&format!("<rect fill=\"{}\"/>", "x".repeat(10_000)));
    assert!(reason.len() < 500, "{} bytes", reason.len());
}

#[test]
fn what_is_not_drawn_here_is_refused() {
    for (content, expected) in [
        ("<image href=\"a.png\"/>", "<image>"),
        ("<use href=\"#a\"/>", "<use>"),
        ("<foreignObject/>", "<foreignObject>"),
        ("<style>a { fill: red }</style>", "<style>"),
        ("<script>alert(1)</script>", "<script>"),
        ("<a href=\"b.html\"><circle r=\"1\"/></a>", "<a>"),
        ("<defs/>", "<defs>"),
        ("<animate/>", "<animate>"),
        ("<svg/>", "inside another"),
        ("<title><script/></title>", "<script>"),
        (
            "<circle r=\"1\"><circle r=\"1\"/></circle>",
            "inside a <circle>",
        ),
        ("<rect fill=\"url(#a)\"/>", "not a plain color"),
        (
            "<rect fill=\"url(file:///etc/passwd)\"/>",
            "not a plain color",
        ),
        ("<rect fill=\"currentColor\"/>", "not a plain color"),
        ("<rect fill=\"#12345\"/>", "not a plain color"),
        ("<rect style=\"fill:red\"/>", "“style”"),
        ("<rect class=\"a\"/>", "“class”"),
        ("<rect href=\"a\"/>", "“href”"),
        ("<rect filter=\"url(#a)\"/>", "“filter”"),
        ("<rect onclick=\"a()\"/>", "“onclick”"),
        ("<line marker-end=\"url(#a)\"/>", "“marker-end”"),
        (
            "<rect xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:href=\"a\"/>",
            "“href”",
        ),
        ("<?other run?>", "instruction"),
        (
            "<text transform=\"rotate(90)\">a</text>",
            "turned or stretched",
        ),
        ("<text stroke=\"red\">a</text>", "outline"),
        ("<text x=\"1 2 3\">abc</text>", "not a usable number"),
        (
            "<path d=\"M0 0H9\" stroke=\"red\" transform=\"scale(1 2)\"/>",
            "stretches a line",
        ),
        ("<rect width=\"-1\"/>", "below 0"),
        ("<rect width=\"50%\"/>", "not a usable number"),
        ("<rect width=\"nan\"/>", "not a usable number"),
        ("&other;", "cannot be read"),
    ] {
        let reason = refused(content);
        assert!(reason.contains(expected), "{reason:?} is not {expected:?}");
        assert!(reason.contains("setting 2"), "{reason:?}");
    }
    let with_entity = format!(
        "<!DOCTYPE svg [<!ENTITY a SYSTEM \"file:///etc/passwd\">]>{}",
        svg("<text>&a;</text>")
    );
    let page = page(json!({"values": [1, 2], "svgs": [svg(PAPER), with_entity]}));
    assert!(!refused_page(&page).is_empty());
    let own_entity = format!(
        "<!DOCTYPE svg [<!ENTITY a \"b\">]>{}",
        svg("<text>&a;</text>")
    );
    assert!(!refused_page(&page_with(own_entity)).is_empty());
}

#[test]
fn every_path_command_is_read() {
    use Command::{Close, Cubic, Line, Move, Quadratic};
    for (data, commands, numbers) in [
        ("M1 2L3 4", vec![Move, Line], vec![1., 2., 3., 4.]),
        ("m1 2 3 4", vec![Move, Line], vec![1., 2., 4., 6.]),
        ("M1 2 3 4", vec![Move, Line], vec![1., 2., 3., 4.]),
        ("M1,2l3-4", vec![Move, Line], vec![1., 2., 4., -2.]),
        (
            "M1 2H5V6",
            vec![Move, Line, Line],
            vec![1., 2., 5., 2., 5., 6.],
        ),
        (
            "M1 2h5v6",
            vec![Move, Line, Line],
            vec![1., 2., 6., 2., 6., 8.],
        ),
        (
            "M0 0C1 2 3 4 5 6S9 9 8 8",
            vec![Move, Cubic, Cubic],
            vec![0., 0., 1., 2., 3., 4., 5., 6., 7., 8., 9., 9., 8., 8.],
        ),
        (
            "M1 1c1 2 3 4 5 6s2 2 3 3",
            vec![Move, Cubic, Cubic],
            vec![1., 1., 2., 3., 4., 5., 6., 7., 8., 9., 8., 9., 9., 10.],
        ),
        (
            "M0 0Q1 2 4 4T8 8",
            vec![Move, Quadratic, Quadratic],
            vec![0., 0., 1., 2., 4., 4., 7., 6., 8., 8.],
        ),
        (
            "M1 1q1 2 4 4t2 2",
            vec![Move, Quadratic, Quadratic],
            vec![1., 1., 2., 3., 5., 5., 8., 7., 7., 7.],
        ),
        // Nothing to mirror after a line.
        (
            "M0 0L4 4S9 9 8 8",
            vec![Move, Line, Cubic],
            vec![0., 0., 4., 4., 4., 4., 9., 9., 8., 8.],
        ),
        // What follows a closed path begins where that one did.
        (
            "M1 2L3 4Zl1 1",
            vec![Move, Line, Close, Move, Line],
            vec![1., 2., 3., 4., 1., 2., 2., 3.],
        ),
        (
            "M.5.5L1e1-2.5E-1",
            vec![Move, Line],
            vec![0.5, 0.5, 10., -0.25],
        ),
        // An arc without radii is a line.
        ("M0 0A0 5 0 0 1 9 9", vec![Move, Line], vec![0., 0., 9., 9.]),
    ] {
        let (read_commands, read_numbers) = path_of(data);
        assert_eq!(read_commands, commands, "{data}");
        assert_near(&read_numbers, &numbers);
    }
    for data in [
        "L1 2",
        "M1",
        "M1 2X3",
        "M0 0A1 1 0 2 0 3 3",
        "1 2",
        "M0 0L1 2 3",
    ] {
        assert!(
            !refused(&format!("<path d=\"{data}\"/>")).is_empty(),
            "{data}"
        );
    }
}

#[test]
fn arcs_go_around_their_center() {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    // Across the four ways between two points of a circle around 10, 0.
    for (flags, center, start, sweep) in [
        ("0 1", [10., 0.], PI, FRAC_PI_2),
        ("1 1", [0., -10.], FRAC_PI_2, TAU - FRAC_PI_2),
        ("0 0", [0., -10.], FRAC_PI_2, -FRAC_PI_2),
        ("1 0", [10., 0.], PI, FRAC_PI_2 - TAU),
    ] {
        let (commands, numbers) = path_of(&format!("M0 0A10 10 0 {flags} 10 -10"));
        assert_eq!(commands, [Command::Move, Command::Arc]);
        assert_near(&numbers[2..7], &[center[0], center[1], 10., 10., 0.]);
        let turn = (numbers[7] - start).rem_euclid(TAU);
        assert!(turn.min(TAU - turn) < 1e-3, "{flags}: {}", numbers[7]);
        assert_near(&numbers[8..], &[sweep]);
    }
    // Radii that are too short reach just as far as needed, and the flags need
    // nothing between them.
    let (_, numbers) = path_of("M0 0a1 1 0 0110 0");
    assert_near(&numbers[2..7], &[5., 0., 5., 5., 0.]);
    // A turned ellipse still ends where it should: the line after it begins
    // there.
    let (commands, numbers) = path_of("M0 0A9 4 30 1 0 5 5l1 1");
    assert_eq!(commands.len(), 3);
    assert_near(&numbers[9..], &[6., 6.]);
}

#[test]
fn transforms_are_worked_out_while_reading() {
    let line = |transform: &str| {
        only_path(&format!(
            "<g transform=\"translate(10 20)\"><path d=\"M1 2L3 4\" stroke=\"red\" \
             transform=\"{transform}\"/></g>"
        ))
        .1
    };
    assert_near(&line("translate(5)"), &[16., 22., 18., 24.]);
    assert_near(&line("translate(5,-1)"), &[16., 21., 18., 23.]);
    assert_near(&line("scale(2)"), &[12., 24., 16., 28.]);
    assert_near(&line("rotate(90)"), &[8., 21., 6., 23.]);
    assert_near(&line("rotate(90 1 2)"), &[11., 22., 9., 24.]);
    assert_near(&line("matrix(0 1 -1 0 5 5)"), &[13., 26., 11., 28.]);
    assert_near(&line("translate(1 1), scale(3)"), &[14., 27., 20., 33.]);

    let filled = |transform: &str, shape: &str| {
        only_path(&format!("<g transform=\"{transform}\">{shape}</g>")).1
    };
    let square = "<rect x=\"1\" y=\"2\" width=\"3\" height=\"4\"/>";
    assert_near(
        &filled("skewX(45)", square),
        &[3., 2., 6., 2., 10., 6., 7., 6., 3., 2.],
    );
    // A rectangle that stays one is not made into a path.
    assert_near(&filled("translate(1 1)", square), &[2., 3., 3., 4., 0., 0.]);

    let turned = still(
        "<rect width=\"10\" height=\"10\" rx=\"2\" transform=\"rotate(45)\" \
         stroke=\"red\" stroke-width=\"3\" stroke-dasharray=\"4\"/>\
         <text x=\"5\" y=\"6\" font-size=\"10\" transform=\"translate(1 1) scale(2)\">a</text>\
         <circle cx=\"5\" cy=\"5\" r=\"2\" stroke=\"red\" transform=\"scale(2)\" stroke-width=\"3\"/>",
    );
    let shapes = turned.shapes(0).collect::<Vec<_>>();
    assert!(turned.commands(shapes[0]).contains(&Command::Cubic));
    assert_near(turned.numbers(shapes[1]), &[11., 13.]);
    let lettering = turned.paint(shapes[1]).and_then(|paint| paint.lettering);
    assert_eq!(lettering.map(|lettering| lettering.size), Some(20.));
    assert_near(turned.numbers(shapes[2]), &[10., 10., 4., 4.]);
    let width = |shape| {
        let stroke = turned.paint(shape).and_then(|paint| paint.stroke.as_ref());
        stroke.map(|stroke| stroke.width)
    };
    assert_eq!(width(shapes[2]), Some(6.));
    assert_near(&[width(shapes[0]).unwrap_or_default()], &[3.]);
}

#[test]
fn text_is_placed_piece_by_piece() {
    let labels = |content: &str| drawn_at(&still(content), 0.);
    let label = |text: &str, x: f32, y: f32| (text.to_string(), vec![x, y]);
    assert_eq!(
        labels("<text x=\"5\" y=\"9\">\n  one   two\n</text>"),
        [label("one two", 5., 9.)]
    );
    assert_eq!(
        labels(
            "<text x=\"5\" y=\"9\">T<tspan dy=\"3\" font-size=\"9\">max</tspan><tspan dy=\"-3\"> = 2</tspan></text>"
        ),
        [
            label("T", 5., 9.),
            label("max", 0., 3.),
            label(" = 2", 0., -3.),
        ]
    );
    assert_eq!(
        labels(
            "<text x=\"5\" y=\"9\">\n<tspan>one</tspan>\n<tspan x=\"5\" dy=\"12\">two</tspan>\
             <tspan x=\"6\" y=\"40\">three</tspan></text>"
        ),
        [
            label("one", 5., 9.),
            label("two", 5., 21.),
            label("three", 6., 40.),
        ]
    );
    assert_eq!(
        labels("<text>&lt;a &amp; b\u{a0} </text>"),
        [label("<a & b\u{a0}", 0., 0.)]
    );
    assert!(labels("<text> </text><rect/>").len() == 1);
}

#[test]
fn numbers_are_shown_as_a_person_writes_them() {
    let shown = |values: serde_json::Value, unit: &str| {
        let count = values.as_array().map_or(0, Vec::len);
        let page = page(json!({
            "label": "a", "values": values, "unit": unit, "svgs": vec![svg(PAPER); count],
        }));
        let diagram = read_diagram(page.as_bytes()).expect("the page has a diagram");
        diagram.values.join("; ")
    };
    assert_eq!(
        shown(json!([-0.5, -0.0, 0.1 + 0.2, 1.0, 1200, 1.2]), "m"),
        "\u{2212}0.5 m; 0 m; 0.3 m; 1 m; 1200 m; 1.2 m"
    );
    assert_eq!(shown(json!([-2.8e-17, 0.1]), ""), "0; 0.1");
    assert_eq!(shown(json!([1e-6, 2e-6]), "m"), "0.000001 m; 0.000002 m");
    assert_eq!(shown(json!([-30, 30]), "°"), "\u{2212}30°; 30°");
    assert_eq!(shown(json!([20, 30]), "°C"), "20 °C; 30 °C");
    assert_eq!(shown(json!([20, 30]), "%"), "20 %; 30 %");
    assert_eq!(
        shown(json!(["-30°", "x-1", " a -2 "]), ""),
        "\u{2212}30°; x-1; a \u{2212}2"
    );
}

#[test]
fn a_caption_reads_as_an_equation_or_in_words() {
    let caption = |label: &str| {
        let page = page(json!({
            "label": label, "values": [0.5, 1], "unit": "m", "svgs": [svg(PAPER), svg(PAPER)],
        }));
        let diagram = read_diagram(page.as_bytes()).expect("the page has a diagram");
        diagram.caption(0).to_string()
    };
    assert_eq!(caption("α"), "α = 0.5 m");
    assert_eq!(caption("a/b ="), "a/b = 0.5 m");
    assert_eq!(caption("Outlet height"), "Outlet height 0.5 m");
    assert_eq!(caption(""), "0.5 m");
}

#[test]
fn a_setting_is_said_only_if_every_drawing_says_it() {
    let says = |first: &str, second: &str| {
        let page = page(json!({
            "label": "φ", "values": [-1.2, 12], "unit": "m",
            "svgs": [svg(first), svg(second)],
        }));
        let diagram = read_diagram(page.as_bytes()).expect("the page has a diagram");
        diagram.says_setting
    };
    let second = "<text>turned by φ = 12 m</text>";
    assert!(says("<text>φ = \u{2212}1.2 m</text>", second));
    assert!(says(
        "<text>φ = \u{2212}1.200 m</text>",
        "<text>φ = 12.0 m</text>"
    ));
    assert!(says("<text>φ=-1.2\u{a0}m, at most</text>", second));
    assert!(says(
        "<text>φ<tspan> = \u{2212}1.2 m</tspan></text>",
        second
    ));
    for other in [
        "",
        "<text>φ = \u{2212}1.25 m</text>",
        "<text>φ = \u{2212}1.205 m</text>",
        "<text>φ = \u{2212}12 m</text>",
        "<text>φ = \u{2212}1.2 mm</text>",
        "<text>2φ = \u{2212}1.2 m</text>",
        "<text>φ</text><text>= \u{2212}1.2 m</text>",
        "<desc>φ = \u{2212}1.2 m</desc>",
    ] {
        assert!(!says(other, second), "{other}");
    }
}

#[test]
fn equal_shapes_are_kept_once() {
    let drawing = |x: u32| {
        format!("{PAPER}<path d=\"M0 50H200\" stroke=\"red\"/><circle cx=\"{x}\" r=\"4\"/>")
    };
    let drawings = (0..50).map(drawing).collect::<Vec<_>>();
    let drawings = drawings.iter().map(String::as_str).collect::<Vec<_>>();
    let diagram = diagram(&drawings);
    assert_eq!(diagram.distinct_shape_count(), 51);
    assert_eq!(diagram.shapes(49).count(), 2);
    let page_size = page_of(&drawings).len();
    assert!(
        diagram.byte_size() * 2 < page_size,
        "{}",
        diagram.byte_size()
    );
}

#[test]
fn shapes_glide_between_two_settings() {
    let drawing = |x: u32, end: u32, value: &str| {
        format!(
            "{PAPER}<rect x=\"{x}\" y=\"0\" width=\"10\" height=\"{end}\" fill=\"red\"/>\
             <line x1=\"0\" y1=\"0\" x2=\"{end}\" y2=\"0\" stroke=\"blue\"/>\
             <polygon points=\"{end},0 {x},4 {x},8\" fill=\"blue\"/>\
             <text x=\"{x}\" y=\"9\">{value}</text>"
        )
    };
    let diagram = diagram(&[&drawing(0, 40, "1 kN"), &drawing(10, 60, "2 kN")]);
    assert_eq!(
        drawn_at(&diagram, 0.25),
        [
            ("rectangle".to_string(), vec![2.5, 0., 10., 45., 0., 0.]),
            ("path".to_string(), vec![0., 0., 45., 0.]),
            ("path".to_string(), vec![45., 0., 2.5, 4., 2.5, 8.]),
            ("1 kN".to_string(), vec![2.5, 9.]),
        ]
    );
    // The same way from the other side, where the label is the other one.
    let from_other_side = drawn_at(&diagram, 0.75);
    assert_eq!(
        from_other_side[1],
        ("path".to_string(), vec![0., 0., 55., 0.])
    );
    assert_eq!(from_other_side[3], ("2 kN".to_string(), vec![7.5, 9.]));
    assert_eq!(drawn_at(&diagram, 1.), drawn_at(&diagram, 1.0004));
    assert_eq!(drawn_at(&diagram, 9.), drawn_at(&diagram, 1.));
    assert_eq!(drawn_at(&diagram, -9.), drawn_at(&diagram, 0.));
    assert_eq!(drawn_at(&diagram, f32::NAN), drawn_at(&diagram, 0.));
}

#[test]
fn labels_are_never_in_between() {
    let drawings = ["10 kN", "20 kN", "30 kN"].map(|text| format!("<text>{text}</text>"));
    let diagram = diagram(&drawings.each_ref().map(String::as_str));
    for step in 0..=40 {
        let position = step as f32 / 20.;
        let label = &drawn_at(&diagram, position)[0].0;
        let nearest = ["10 kN", "20 kN", "30 kN"][diagram.nearest(position)];
        assert_eq!(label, nearest, "at {position}");
    }
}

#[test]
fn a_jump_looks_like_a_jump() {
    let mark = |x: u32| format!("<circle cx=\"{x}\" cy=\"5\" r=\"3\"/>");
    let glides = diagram(&[&mark(0), &mark(24)]);
    assert_eq!(drawn_at(&glides, 0.25)[0].1, [6., 5., 3., 3.]);
    let jumps = diagram(&[&mark(0), &mark(25)]);
    assert_eq!(drawn_at(&jumps, 0.49)[0].1, [0., 5., 3., 3.]);
    assert_eq!(drawn_at(&jumps, 0.51)[0].1, [25., 5., 3., 3.]);

    // Neither another color, another width nor another path is the same shape.
    for (first, second) in [
        (
            "<path d=\"M0 0H9\" stroke=\"red\"/>",
            "<path d=\"M0 1H9\" stroke=\"blue\"/>",
        ),
        (
            "<path d=\"M0 0H9\" stroke=\"red\"/>",
            "<path d=\"M0 1H9\" stroke=\"red\" stroke-width=\"2\"/>",
        ),
        ("<path d=\"M0 0H9V9\"/>", "<path d=\"M0 1H9V9H1\"/>"),
        ("<rect width=\"9\" height=\"9\"/>", "<circle r=\"9\"/>"),
    ] {
        let diagram = diagram(&[first, second]);
        assert_eq!(drawn_at(&diagram, 0.4), drawn_at(&diagram, 0.));
        assert_eq!(drawn_at(&diagram, 0.6), drawn_at(&diagram, 1.));
    }
}

#[test]
fn the_others_glide_on_when_one_is_missing() {
    let mark = |x: u32| format!("<circle cx=\"{x}\" cy=\"5\" r=\"3\"/>");
    // The first of three is gone, though the second would do for it.
    let diagram = diagram(&[&(mark(0) + &mark(20) + &mark(40)), &(mark(22) + &mark(42))]);
    let centers = |position| {
        drawn_at(&diagram, position)
            .into_iter()
            .map(|(_, numbers)| numbers[0])
            .collect::<Vec<_>>()
    };
    assert_eq!(centers(0.25), [0., 20.5, 40.5]);
    assert_eq!(centers(0.75), [21.5, 41.5]);
}

#[test]
fn an_arc_between_two_settings_is_an_arc() {
    // Its beginning passes from one end of the range of angles to the other.
    let drawing = |y: f32| format!("<path d=\"M0 {y}A10 10 0 0 1 10 -10\" stroke=\"red\"/>");
    let diagram = diagram(&[&drawing(-0.5), &drawing(0.5)]);
    for (_, numbers) in drawn_at(&diagram, 0.4) {
        let (across, down) = (numbers[7].cos(), numbers[7].sin());
        assert!(across < -0.99 && down.abs() < 0.1, "{numbers:?}");
        assert!((numbers[4] - 10.).abs() < 0.3, "{numbers:?}");
    }
}

fn contrast(color: Hsla, background: Hsla) -> f32 {
    let light = |color: Hsla| {
        let channel = |value: f32| {
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        let color = color.to_rgb();
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b) + 0.05
    };
    let (color, background) = (light(color), light(background));
    color.max(background) / color.min(background)
}

/// A page of the given paper with one shape of each color, on a note.
fn colors_on_note(paper: u32, colors: &[u32], background: u32, text: u32) -> Vec<Hsla> {
    let shapes = std::iter::once(format!(
        "<rect width=\"200\" height=\"100\" fill=\"#{paper:06x}\"/>"
    ))
    .chain(
        colors
            .iter()
            .map(|color| format!("<circle r=\"5\" fill=\"#{color:06x}\"/>")),
    )
    .collect::<String>();
    let diagram = still(&shapes);
    let shown = note_colors(&diagram, rgb(background).into(), rgb(text).into());
    colors
        .iter()
        .map(|color| {
            let index = diagram.colors.iter().position(|known| known.0 == *color);
            shown[index.expect("the color is kept")]
        })
        .collect()
}

#[test]
fn on_a_light_note_only_the_paper_changes() {
    let colors = [0xfafafa, 0x20304a, 0xdde8fa, 0xb03070];
    let shown = colors_on_note(0xfafafa, &colors, 0xeeeeee, 0x111111);
    assert_eq!(shown[0], rgb(0xeeeeee).into());
    for (shown, color) in shown.iter().zip(colors).skip(1) {
        assert_eq!(*shown, rgb(color).into());
    }
    // The same for a dark drawing on a dark note.
    let shown = colors_on_note(0x101820, &[0x101820, 0x80b0ff], 0x202020, 0xffffff);
    assert_eq!(shown, [rgb(0x202020).into(), rgb(0x80b0ff).into()]);
}

#[test]
fn on_a_dark_note_lightness_is_turned_over() {
    let ink = 0x20304a;
    let grey = 0x606060;
    let accents = [0x2060d0, 0xb03070, 0x087a60];
    let (pale, guide) = (0xdde8fa, 0xb0c0d4);
    let background = Hsla::from(rgb(0x1c1c24));
    let colors = [ink, grey, accents[0], accents[1], accents[2], pale, guide];
    let shown = colors_on_note(0xfafafa, &colors, 0x1c1c24, 0xffffff);
    assert_eq!(
        colors_on_note(0xfafafa, &[0xfafafa], 0x1c1c24, 0xffffff),
        [background]
    );

    let contrasts = shown
        .iter()
        .map(|color| contrast(*color, background))
        .collect::<Vec<_>>();
    assert!(contrasts[0] > 12., "ink: {contrasts:?}");
    assert!(
        contrasts[1..5].iter().all(|contrast| *contrast > 5.),
        "text and lines: {contrasts:?}"
    );
    assert!(
        contrasts[5] > 1.3 && contrasts[5] < 2.5,
        "a fill: {contrasts:?}"
    );
    assert!(
        contrasts[6] > 2.5 && contrasts[6] < 5.,
        "a guide: {contrasts:?}"
    );

    let hue = |color: Hsla| theme::hsla_to_oklch(color).hue;
    for (color, shown) in colors.into_iter().zip(&shown).skip(2) {
        let turn = (hue(rgb(color).into()) - hue(*shown)).rem_euclid(360.);
        assert!(turn.min(360. - turn) < 6., "{color:06x}: {turn}");
    }
    assert!(
        theme::hsla_to_oklch(shown[1]).chroma < 0.01,
        "grey stays grey"
    );
}

struct Note<'a> {
    cx: &'a mut VisualTestContext,
    painter: DiagramPainter,
    diagram: Arc<Diagram>,
    surroundings: Surroundings,
}

fn note<'a>(diagram: Diagram, cx: &'a mut TestAppContext) -> Note<'a> {
    init_test(cx);
    Note {
        cx: cx.add_empty_window(),
        painter: DiagramPainter::default(),
        diagram: Arc::new(diagram),
        surroundings: Surroundings {
            background: gpui::white(),
            text: gpui::black(),
            font: font("Helvetica"),
        },
    }
}

fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

impl Note<'_> {
    fn paint(&mut self, position: f32, bounds: Bounds<Pixels>) -> &[Mark] {
        let Self {
            cx,
            painter,
            diagram,
            surroundings,
        } = self;
        cx.update(|window, _| {
            painter.marks(diagram, position, bounds, surroundings, window);
        });
        cx.update(|window, _| painter.marks(diagram, position, bounds, surroundings, window))
    }
}

#[gpui::test]
fn a_drawing_is_built_only_when_it_changes(cx: &mut TestAppContext) {
    let mark = |x: u32| format!("{PAPER}<circle cx=\"{x}\" cy=\"5\" r=\"3\" fill=\"red\"/>");
    let mut note = note(diagram(&[&mark(0), &mark(20)]), cx);
    let place = bounds(10., 10., 400., 200.);
    note.paint(0., place);
    note.paint(0., place);
    // Not far enough to be seen.
    note.paint(0.0002, place);
    assert_eq!(note.painter.build_count, 1);
    note.paint(0.5, place);
    assert_eq!(note.painter.build_count, 2);
    note.paint(0.5, bounds(10., 10., 300., 150.));
    assert_eq!(note.painter.build_count, 3);
    note.surroundings.background = gpui::black();
    note.surroundings.text = gpui::white();
    note.paint(0.5, bounds(10., 10., 300., 150.));
    assert_eq!(note.painter.build_count, 4);
}

#[gpui::test]
fn plain_rectangles_on_whole_pixels_are_quads(cx: &mut TestAppContext) {
    let drawing = format!(
        "{PAPER}<rect x=\"10\" y=\"10\" width=\"20\" height=\"20\" fill=\"red\"/>\
         <rect x=\"10.1\" y=\"10\" width=\"20\" height=\"20\" fill=\"red\"/>\
         <rect x=\"10\" y=\"10\" width=\"20\" height=\"20\" rx=\"3\" fill=\"red\"/>\
         <rect x=\"10\" y=\"10\" width=\"0\" height=\"20\" fill=\"red\" stroke=\"red\"/>\
         <rect x=\"10\" y=\"10\" width=\"20\" height=\"20\" fill=\"none\"/>\
         <rect x=\"10\" y=\"10\" width=\"20\" height=\"20\" fill=\"red\" stroke=\"blue\"/>"
    );
    let mut note = note(still(&drawing), cx);
    let marks = note.paint(0., bounds(5., 5., 200., 100.));
    let kinds = marks
        .iter()
        .map(|mark| match mark {
            Mark::Quad(bounds, _) => format!("quad at {}", bounds.origin.x),
            Mark::Path(..) => "path".to_string(),
            Mark::Label(..) => "label".to_string(),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        ["quad at 15px", "path", "path", "quad at 15px", "path"]
    );
}

#[gpui::test]
fn labels_stand_on_their_baseline(cx: &mut TestAppContext) {
    let drawing = "<text x=\"100\" y=\"50\" font-size=\"10\">abc</text>\
        <text x=\"100\" y=\"50\" font-size=\"10\" text-anchor=\"middle\">abc</text>\
        <text x=\"100\" y=\"50\" font-size=\"10\" text-anchor=\"end\">a<tspan dy=\"2\">b</tspan></text>";
    let mut note = note(still(drawing), cx);
    let marks = note.paint(0., bounds(0., 0., 400., 200.));
    let labels = marks
        .iter()
        .map(|mark| match mark {
            Mark::Label(line, origin) => {
                assert_eq!(line.font_size, px(20.));
                (origin.x, origin.y + line.ascent, line.width())
            }
            _ => panic!("only labels are drawn"),
        })
        .collect::<Vec<_>>();
    let &[start, middle, first, second] = labels.as_slice() else {
        panic!("{labels:?}");
    };
    assert!(start.2 > px(0.));
    assert_eq!((start.0, start.1), (px(200.), px(100.)));
    assert_eq!((middle.0, middle.1), (px(200.) - middle.2 / 2., px(100.)));
    assert_eq!(first.0, px(200.) - first.2 - second.2);
    assert_eq!((second.0, second.1), (first.0 + first.2, px(104.)));
}

#[gpui::test]
fn a_diagram_can_be_painted(cx: &mut TestAppContext) {
    let drawing = format!(
        "{PAPER}<path d=\"M10 10A20 20 0 0 1 50 50Q3 3 9 9C1 2 3 4 5 6Z\" stroke=\"red\" \
         stroke-dasharray=\"3 2 1\"/><line x1=\"5\" y1=\"5\" x2=\"5\" y2=\"5\" stroke=\"red\" \
         stroke-dasharray=\"6\" stroke-linecap=\"round\"/><text x=\"5\" y=\"5\">a</text>"
    );
    let note = note(still(&drawing), cx);
    let Note {
        cx,
        mut painter,
        diagram,
        surroundings,
    } = note;
    cx.draw(point(px(0.), px(0.)), size(px(300.), px(300.)), |_, _| {
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let place = bounds(0., 0., 200., 100.);
                painter.paint(&diagram, 0.3, place, &surroundings, window, cx);
                assert_eq!(painter.build_count, 1);
            },
        )
    });
}

#[gpui::test]
fn nothing_is_painted_outside_the_canvas(cx: &mut TestAppContext) {
    let drawing =
        format!("{PAPER}<rect x=\"-50\" y=\"-50\" width=\"900\" height=\"900\" fill=\"red\"/>");
    let Note {
        cx,
        mut painter,
        diagram,
        surroundings,
    } = note(still(&drawing), cx);
    let place = bounds(20., 30., 200., 100.);
    cx.draw(point(px(0.), px(0.)), size(px(300.), px(300.)), |_, _| {
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                painter.paint(&diagram, 0., place, &surroundings, window, cx);
            },
        )
    });
    let (quads, scale) = cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
    assert_eq!(quads.len(), 1);
    assert_eq!(quads[0].content_mask.bounds, place.scale(scale));
}

async fn store(cx: &mut TestAppContext) -> (Arc<FakeFs>, Entity<DiagramStore>) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/notes"),
        json!({
            "good.html": page_of(&["<circle r=\"1\"/>", "<circle r=\"2\"/>"]),
            "plain.html": "<p>hello</p>",
            "folder.html": {},
        }),
    )
    .await;
    let store = cx.update(|cx| DiagramStore::new(fs.clone(), cx));
    (fs, store)
}

fn show(store: &Entity<DiagramStore>, file: &str, cx: &mut TestAppContext) -> ShownPage {
    let path = Path::new(path!("/notes")).join(file);
    let shown = store.update(cx, |store, cx| store.show(&path, cx));
    cx.run_until_parked();
    shown
}

/// How many settings the page has.
fn state(shown: &ShownPage, cx: &TestAppContext) -> String {
    shown.page().read_with(cx, |page, _| match page.state() {
        DiagramState::Reading => "reading".to_string(),
        DiagramState::Ready(diagram) => format!("{} settings", diagram.setting_count()),
        DiagramState::Unusable => "no diagram".to_string(),
    })
}

#[gpui::test]
async fn a_page_is_read_in_the_background(cx: &mut TestAppContext) {
    let (_, store) = store(cx).await;
    let path = Path::new(path!("/notes/good.html"));
    let first = store.update(cx, |store, cx| store.show(path, cx));
    assert_eq!(state(&first, cx), "reading");
    cx.run_until_parked();
    assert_eq!(state(&first, cx), "2 settings");
    let second = show(&store, "good.html", cx);
    assert_eq!(first.page(), second.page());

    let plain = show(&store, "plain.html", cx);
    assert_eq!(state(&plain, cx), "no diagram");
    let missing = show(&store, "missing.html", cx);
    assert_eq!(state(&missing, cx), "no diagram");
    let folder = show(&store, "folder.html", cx);
    assert_eq!(state(&folder, cx), "no diagram");
}

#[gpui::test]
async fn a_changed_file_is_read_again(cx: &mut TestAppContext) {
    let (fs, store) = store(cx).await;
    let shown = show(&store, "good.html", cx);
    let changes = cx.update(|cx| {
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        cx.observe(shown.page(), {
            let changes = changes.clone();
            move |_, _| changes.set(changes.get() + 1)
        })
        .detach();
        changes
    });
    let write = async |text: &str| {
        fs.write(Path::new(path!("/notes/good.html")), text.as_bytes())
            .await
            .expect("the file is written");
    };
    write(&page_of(&["<circle r=\"1\"/>"; 3])).await;
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(state(&shown, cx), "3 settings");
    assert_eq!(changes.get(), 1);

    // Caught halfway through being written, it stays as it was until the rest
    // is there.
    write("<script id=\"frames\">{").await;
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(state(&shown, cx), "3 settings");
    write(&page_of(&["<circle r=\"1\"/>"; 4])).await;
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(state(&shown, cx), "4 settings");

    write("<p>now an ordinary page</p>").await;
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(state(&shown, cx), "no diagram");
}

#[gpui::test]
async fn a_page_nobody_shows_is_let_go_of(cx: &mut TestAppContext) {
    let (_, store) = store(cx).await;
    let kept = |cx: &TestAppContext| store.read_with(cx, |store, _| store.kept_count());
    let first = show(&store, "good.html", cx);
    let second = show(&store, "good.html", cx);
    let page = first.page().downgrade();
    drop(first);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(kept(cx), 1);

    drop(second);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(20));
    cx.run_until_parked();
    // Back in time: it is there at once.
    let again = store.update(cx, |store, cx| {
        store.show(Path::new(path!("/notes/good.html")), cx)
    });
    assert_eq!(state(&again, cx), "2 settings");
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(kept(cx), 1);

    drop(again);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    assert_eq!(kept(cx), 0);
    assert!(page.upgrade().is_none());
}
