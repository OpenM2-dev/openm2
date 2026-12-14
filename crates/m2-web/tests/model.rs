//! The model's path the page reads, and the addresses it fetches.

use m2_web::model::{asset_url, model_path};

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
