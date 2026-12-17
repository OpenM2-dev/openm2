//! The model's path the page reads, the addresses it fetches, and the
//! launcher's picture beside it.

use m2_web::model::{asset_url, model_path, picture_beside};

#[test]
fn the_page_names_a_model_from_the_folders_root() {
    assert_eq!(model_path("/npc/a.glb").unwrap(), "npc/a.glb");
    assert_eq!(model_path("npc/./a.glb").unwrap(), "npc/a.glb");
    assert_eq!(
        model_path("../a.glb").unwrap_err(),
        "`../a.glb`: it leaves the asset folder"
    );
    assert!(model_path("").is_err());
}

#[test]
fn addresses_encode_each_name() {
    assert_eq!(
        asset_url("ymir work/pc/warrior/warrior_4-1.png"),
        "assets/ymir%20work/pc/warrior/warrior_4-1.png"
    );
    assert_eq!(asset_url("a#b?c/é.png"), "assets/a%23b%3Fc/%C3%A9.png");
}

#[test]
fn the_launchers_picture_is_a_png_beside_the_page() {
    assert_eq!(picture_beside("openm2-banner.png"), Ok("openm2-banner.png"));
    assert_eq!(picture_beside("Banner_2.PNG"), Ok("Banner_2.PNG"));
    for name in [
        "../banner.png",
        "img/banner.png",
        r"img\banner.png",
        "banner.jpg",
        ".png",
        "https://example.com/a.png",
        "a b.png",
        "bänner.png",
    ] {
        assert!(picture_beside(name).is_err(), "{name}");
    }
    assert!(picture_beside(&format!("{}.png", "a".repeat(61))).is_err());
}
