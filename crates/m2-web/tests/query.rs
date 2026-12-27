//! What the page's address asks for.

use std::collections::HashMap;

use m2_scene::{MapParts, Viewpoint};
use m2_web::query::{MapRequest, Request, agent, imported, request, this_machine, world_again};

fn ask(query: &[(&str, &str)]) -> Result<Option<Request>, String> {
    let params: HashMap<&str, &str> = query.iter().copied().collect();
    request(|name| params.get(name).map(|v| (*v).to_owned()))
}

#[test]
fn a_model_a_map_a_server_or_nothing() {
    assert_eq!(
        ask(&[("model", "/npc/a.glb")]),
        Ok(Some(Request::Model("npc/a.glb".to_owned())))
    );
    assert_eq!(ask(&[]), Ok(None));
    assert_eq!(
        ask(&[("server", "wss://play.example.org:11443")]),
        Ok(Some(Request::Server(
            "wss://play.example.org:11443".to_owned()
        )))
    );
    assert_eq!(
        ask(&[("map", "metin2_map_a1/")]),
        Ok(Some(Request::Map(MapRequest {
            name: "metin2_map_a1".to_owned(),
            parts: MapParts::default(),
            viewpoint: Viewpoint::default(),
            fog: false,
        })))
    );
}

#[test]
fn a_map_is_looked_at_as_view_map_looks() {
    let Ok(Some(Request::Map(map))) = ask(&[
        ("map", "a1"),
        ("at", "120.5, 80"),
        ("radius", "300"),
        ("distance", "50"),
        ("yaw", "-90"),
        ("pitch", "90"),
        ("above", "2"),
        ("objects", "0"),
        ("effects", "0"),
        ("fog", "1"),
    ]) else {
        panic!("a map");
    };
    assert_eq!(
        map.viewpoint,
        Viewpoint {
            at: Some((120.5, 80.0)),
            above: 2.0,
            distance: Some(50.0),
            yaw: -90.0,
            pitch: 90.0,
        }
    );
    assert_eq!(map.parts.focus, Some((12_050.0, 8_000.0)));
    assert_eq!(map.parts.radius, Some(30_000.0));
    assert!(!map.parts.objects && !map.parts.effects && map.fog);
}

#[test]
fn what_is_not_a_place_or_a_number_is_refused() {
    assert_eq!(
        ask(&[("map", "../secret")]),
        Err("?map=`../secret`: it leaves the asset folder".to_owned())
    );
    assert_eq!(
        ask(&[("map", "a1"), ("at", "12")]),
        Err("?at=`12` is not X,Y".to_owned())
    );
    assert_eq!(
        ask(&[("map", "a1"), ("yaw", "NaN")]),
        Err("?yaw=`NaN` is not a number".to_owned())
    );
}

#[test]
fn the_import_and_what_reads_from_it() {
    assert_eq!(ask(&[("import", "")]), Ok(Some(Request::Import(None))));
    assert_eq!(
        ask(&[("import", ""), ("helpers", "4")]),
        Ok(Some(Request::Import(Some(4))))
    );
    assert_eq!(
        ask(&[("import", ""), ("helpers", "0")]),
        Ok(Some(Request::Import(Some(0))))
    );
    for wrong in ["-1", "two", "65", ""] {
        assert!(
            ask(&[("import", ""), ("helpers", wrong)]).is_err(),
            "{wrong}"
        );
    }
    let param = |query: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            query
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    };
    assert!(imported(param(&[("map", "a1"), ("imported", "1")])));
    assert!(!imported(param(&[("map", "a1"), ("imported", "0")])));
    assert!(!imported(param(&[("map", "a1")])));
}

/// `?play` plays from the Servers board; `?play=ADDRESS` puts the game's
/// own server first on it, its address as given, without the spaces
/// around it.
#[test]
fn the_game_with_its_own_server_or_without() {
    assert_eq!(ask(&[("play", "")]), Ok(Some(Request::Play(None))));
    assert_eq!(ask(&[("play", "  ")]), Ok(Some(Request::Play(None))));
    assert_eq!(
        ask(&[("play", " wss://play.example.org ")]),
        Ok(Some(Request::Play(Some(
            "wss://play.example.org".to_owned()
        ))))
    );
}

/// Singleplayer: the worlds' list, or a world played by its name, as
/// given without the spaces around it.
#[test]
fn singleplayer_lists_the_worlds_or_plays_one() {
    assert_eq!(
        ask(&[("singleplayer", "")]),
        Ok(Some(Request::Singleplayer(None)))
    );
    assert_eq!(
        ask(&[("singleplayer", "  ")]),
        Ok(Some(Request::Singleplayer(None)))
    );
    assert_eq!(
        ask(&[("singleplayer", " My world ")]),
        Ok(Some(Request::Singleplayer(Some("My world".to_owned()))))
    );
}

#[test]
fn an_agent_plays_only_when_asked_and_only_on_this_machine() {
    let asked =
        |value: Option<&str>| agent(|name| value.filter(|_| name == "agent").map(str::to_owned));
    assert!(asked(Some("")) && asked(Some("1")));
    assert!(!asked(None) && !asked(Some("0")));
    // Its world played again on another load of the page keeps it.
    assert_eq!(world_again("Trial", true), "?singleplayer=Trial&agent");
    assert_eq!(world_again("Trial", false), "?singleplayer=Trial");
    for host in ["127.0.0.1", "localhost", "[::1]"] {
        assert!(this_machine(host), "{host}");
    }
    for host in [
        "web.example.org",
        "localhost.example.org",
        "127.0.0.1.example.org",
        "",
    ] {
        assert!(!this_machine(host), "{host}");
    }
}
