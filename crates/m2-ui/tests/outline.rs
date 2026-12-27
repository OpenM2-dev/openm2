//! The interface told in words ([`Ui::outline`]) and the points where a
//! click reaches a node ([`Ui::spot`]), without fonts.

use m2_ui::{Fonts, Layout, OutOfReach, Place, Rect, Shown, Shows, Skins, SlotItem, Ui, UiEvent};

const SKINS: &str = r#"(
    font: (families: ["Tahoma"], size: 12),
    text_colour: (230, 230, 230, 255),
    skins: {
        "dark": Colour((0, 0, 0, 128)),
        "knob": Colour((200, 200, 200, 255)),
        "button": Button(normal: "", hover: "", down: "",
                         text_colour: (255, 255, 255, 255), fallback: (100, 80, 60, 255)),
        "red": Gauge(slot: "dark", fill: "", inset: (0, 0, 0, 0), fallback: (200, 0, 0, 255)),
    },
)"#;

/// A board at (0, 0), 200 × 200, and a smaller one over its right half.
const LAYOUT: &str = r#"(
    windows: [
        (
            id: "board",
            size: (200, 200),
            kind: Panel(skin: "dark"),
            children: [
                (id: "board.title", size: (100, 16), kind: Text(text: "Board")),
                (id: "board.empty", size: (100, 16), kind: Text(text: "")),
                (id: "board.name", pos: (0, 20), size: (100, 20), kind: Edit(max_chars: 8)),
                (id: "board.secret", pos: (0, 40), size: (100, 20), kind: Edit(max_chars: 8, secret: true)),
                (id: "board.ok", pos: (0, 60), size: (60, 20), kind: Button(skin: "button", text: "OK")),
                (id: "board.wide", pos: (0, 80), size: (200, 20), kind: Button(skin: "button", text: "Wide")),
                (id: "board.under", pos: (120, 100), size: (60, 20), kind: Button(skin: "button", text: "Under")),
                (id: "board.health", pos: (0, 120), size: (60, 10), kind: Gauge(skin: "red", value: 0.5)),
                (id: "board.volume", pos: (0, 130), size: (100, 10), kind: Slider(bar: "dark", knob: "knob", value: 0.5)),
                (id: "board.bag", pos: (0, 140), size: (60, 40), kind: Slots(columns: 3, rows: 2)),
                (id: "board.gone", pos: (0, 180), size: (60, 20), hidden: true, kind: Button(skin: "button", text: "Gone")),
            ],
        ),
        (
            id: "cover",
            pos: (90, 0),
            size: (110, 200),
            kind: Panel(skin: "dark"),
        ),
        (id: "closed", size: (10, 10), hidden: true, kind: Panel(skin: "dark"), children: [
            (id: "closed.ok", size: (10, 10), kind: Button(skin: "button", text: "OK")),
        ]),
    ],
)"#;

fn ui() -> Ui {
    let mut ui = Ui::new(Skins::parse(SKINS).unwrap(), Fonts::empty());
    ui.add(&Layout::parse(LAYOUT).unwrap()).unwrap();
    ui.layout(400.0, 300.0);
    ui
}

/// Clicks `place` of `id` where [`Ui::spot`] says; what the interface
/// tells the application.
fn click(ui: &mut Ui, id: &str, place: Place) -> Vec<UiEvent> {
    let (x, y) = ui.spot(id, place).unwrap();
    ui.pointer_moved(x, y);
    assert!(ui.press(), "{id} takes the click");
    ui.release();
    ui.take_events()
}

fn named<'a>(outline: &'a [Shown], id: &str) -> Option<&'a Shown> {
    outline.iter().find(|shown| shown.id == id)
}

#[test]
fn the_outline_tells_what_is_shown_the_topmost_window_first() {
    let mut ui = ui();
    ui.set_slot(
        "board.bag",
        4,
        Some(SlotItem {
            count: 3,
            ..SlotItem::new("potion.png")
        }),
    );
    ui.set_latched("board.ok", true);
    ui.focus("board.name");
    ui.text_input("Ann");
    let outline = ui.outline();
    let ids: Vec<&str> = outline.iter().map(|shown| shown.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "cover",
            "board",
            "board.title",
            "board.name",
            "board.secret",
            "board.ok",
            "board.wide",
            "board.under",
            "board.health",
            "board.volume",
            "board.bag",
        ],
        "hidden nodes and empty texts are left out"
    );
    let shows = |id: &str| named(&outline, id).unwrap().shows.clone();
    assert_eq!(shows("board"), Shows::Window);
    assert_eq!(shows("board.title"), Shows::Text("Board".to_owned()));
    assert_eq!(
        shows("board.name"),
        Shows::Field {
            text: Some("Ann".to_owned()),
            focused: true
        }
    );
    assert_eq!(
        shows("board.ok"),
        Shows::Button {
            text: "OK".to_owned(),
            latched: true
        }
    );
    assert_eq!(shows("board.health"), Shows::Gauge(0.5));
    let Shows::Slots { cells, items, .. } = shows("board.bag") else {
        panic!("the bag is a grid");
    };
    assert_eq!((cells, items.len()), (6, 1));
    assert_eq!((items[0].0, items[0].1.count), (4, 3));
    assert_eq!(named(&outline, "board.bag").unwrap().window, "board");
}

#[test]
fn a_secret_fields_text_is_never_told() {
    let mut ui = ui();
    ui.focus("board.secret");
    ui.text_input("hunter2");
    let outline = ui.outline();
    assert_eq!(
        named(&outline, "board.secret").unwrap().shows,
        Shows::Field {
            text: None,
            focused: true
        }
    );
    assert!(!format!("{outline:?}").contains("hunter2"));
}

#[test]
fn a_spot_is_where_a_click_reaches_the_node() {
    let mut ui = ui();
    assert_eq!(
        click(&mut ui, "board.ok", Place::Middle),
        [UiEvent::Clicked("board.ok".to_owned())]
    );
    // The click raised the board over the cover; put the cover back.
    ui.raise("cover");
    // The wide button's middle is under the cover: its left part is not.
    let (x, _) = ui.spot("board.wide", Place::Middle).unwrap();
    assert!(x < 90.0, "{x}");
    let events = click(&mut ui, "board.bag", Place::Cell(4));
    assert!(
        matches!(
            &events[..],
            [
                UiEvent::SlotPressed { cell: 4, .. },
                UiEvent::SlotReleased { cell: 4, .. }
            ]
        ),
        "{events:?}"
    );
}

#[test]
fn a_narrow_part_left_free_is_found() {
    let mut ui = ui();
    // The cover leaves 2 pixels of the button's left end free, then a line
    // of 1 at its bottom.
    for (cover, free) in [
        ((2.0, 0.0), Rect::new(0.0, 60.0, 2.0, 20.0)),
        ((-20.0, -121.0), Rect::new(0.0, 79.0, 60.0, 1.0)),
    ] {
        ui.set_pos("cover", cover);
        ui.layout(400.0, 300.0);
        let (x, y) = ui.spot("board.ok", Place::Middle).unwrap();
        assert!(free.contains(x, y), "{cover:?}: {x}, {y}");
    }
    // Off the screen but for its left 5 pixels, and the cover elsewhere.
    ui.set_pos("cover", (0.0, 200.0));
    ui.set_pos("board", (395.0, 0.0));
    ui.layout(400.0, 300.0);
    let (x, _) = ui.spot("board.wide", Place::Middle).unwrap();
    assert!((395.0..400.0).contains(&x), "{x}");
    ui.set_pos("board", (400.0, 0.0));
    ui.layout(400.0, 300.0);
    assert_eq!(
        ui.spot("board.wide", Place::Middle),
        Err(OutOfReach::OffScreen("board.wide".to_owned()))
    );
}

#[test]
fn a_node_wider_than_what_holds_it_is_clicked_inside_it() {
    const LAYOUT: &str = r#"(windows: [
        (id: "w", size: (200, 100), kind: Panel(skin: "dark"), children: [
            (size: (20, 20), kind: Group, children: [
                (id: "w.long", size: (100, 20), kind: Button(skin: "button", text: "Long")),
            ]),
        ]),
    ])"#;
    let mut ui = Ui::new(Skins::parse(SKINS).unwrap(), Fonts::empty());
    ui.add(&Layout::parse(LAYOUT).unwrap()).unwrap();
    ui.layout(400.0, 300.0);
    let (x, _) = ui.spot("w.long", Place::Middle).unwrap();
    assert!(x < 20.0, "{x}");
    assert_eq!(
        click(&mut ui, "w.long", Place::Middle),
        [UiEvent::Clicked("w.long".to_owned())]
    );
}

#[test]
fn a_sliders_spot_gives_it_the_value() {
    let mut ui = ui();
    // Raised, for its right end to be free of the cover.
    ui.raise("board");
    for value in [0.0, 0.25, 1.0] {
        click(&mut ui, "board.volume", Place::Value(value));
        let now = ui.value("board.volume").unwrap();
        assert!((now - value).abs() < 0.02, "{value} became {now}");
    }
}

#[test]
fn what_a_player_cannot_click_has_no_spot() {
    let mut ui = ui();
    let why = |ui: &Ui, id: &str, place| ui.spot(id, place).unwrap_err();
    assert_eq!(
        why(&ui, "board.under", Place::Middle),
        OutOfReach::Covered {
            id: "board.under".to_owned(),
            by: "cover".to_owned()
        }
    );
    assert_eq!(
        why(&ui, "board.under", Place::Middle).to_string(),
        "`board.under` is covered by `cover`"
    );
    let own = |id: &str| id.to_owned();
    assert_eq!(
        why(&ui, "nope", Place::Middle),
        OutOfReach::Unknown(own("nope"))
    );
    for hidden in ["board.gone", "closed.ok"] {
        assert_eq!(
            why(&ui, hidden, Place::Middle),
            OutOfReach::Hidden(own(hidden))
        );
    }
    for still in ["board.title", "board.health", "board"] {
        assert_eq!(
            why(&ui, still, Place::Middle),
            OutOfReach::NotForClicks(own(still))
        );
    }
    for (id, cell) in [("board.bag", 6), ("board.ok", 0)] {
        assert_eq!(
            why(&ui, id, Place::Cell(cell)),
            OutOfReach::NoCell { id: own(id), cell }
        );
    }
    assert_eq!(
        why(&ui, "board.ok", Place::Value(0.5)),
        OutOfReach::NoSlider(own("board.ok"))
    );
    // A screen too small for it.
    ui.layout(400.0, 50.0);
    assert_eq!(
        why(&ui, "board.ok", Place::Middle),
        OutOfReach::OffScreen(own("board.ok"))
    );
}
