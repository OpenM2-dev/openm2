//! Byte-exact vectors for openm2's own protocol.
//!
//! Each vector is the message exactly as it appears on the wire, **frame
//! length included**. `check_c2s`/`check_s2c` test both ways: the message
//! encodes and frames to these bytes, and these bytes deframe and decode to
//! the message. The property tests below check that decoding never panics
//! and that whatever decodes encodes back to the same bytes.
//! Layouts: crates/m2-protocol/packets/openm2.toml.

use m2_protocol::message::{Message, spec_of};
use m2_protocol::profile::openm2::{
    AcceptTrade, Affect, Affects, AnswerEmote, AnswerFriend, AnswerGuild, AnswerParty, AnswerTrade,
    AskEconomy, AskFriend, AskToDuel, AskToJoinParty, AskToTrade, BonusOffer, BuyFromStall,
    CLIENT_MESSAGES, CanBuild, Cast, ChangeBonuses, ChangeSockets, Channel, Character,
    CharacterCreateFailed, CharacterCreated, CharacterList, CharacterMove, CharacterStart, Chat,
    ChooseSkill, ClearQuickSlot, ClientMessage, CloseStall, CloseStoreroom, CloseTrade,
    CreateCharacter, Damage, DisbandGuild, DropGold, DropItem, Duel, Emote, EmoteAsked,
    EmoteNotice, Empire, EnterGame, EntityDied, EntityEffect, EntityEmote, EntityInfo, EntityMount,
    EntityMove, EntityPushed, EntityRemove, EntitySkills, EntitySpawn, EntityStall, EntityUpdate,
    Fishing, Flight, FoundGuild, Friend, FriendAsked, FriendChanged, FriendNotice, Friends,
    GameTime, GiveItem, GroundItemAdd, GroundItemRemove, Guild, GuildAsked, GuildBoard, GuildEnded,
    GuildMember, GuildMemberChanged, GuildMemberLeft, GuildNotice, GuildOffer, GuildPost,
    GuildRank, GuildRankChanged, GuildShown, Hello, Hit, InviteToGuild, InviteToParty, ItemBonus,
    ItemBoost, ItemBoosts, ItemOwnership, ItemSet, KeyLogin, LayItem, LearnSkillGroup, LeaveGame,
    LeaveGuild, LeaveParty, LoginRefused, Loot, LootDrop, MAX_CLIENT_FRAME, MAX_SERVER_FRAME,
    MainCharacter, MonsterLoot, MountCost, MountOffer, MountState, MoveItem, MoveRefused,
    OfferGold, OfferItem, OpenStall, Party, PartyAsked, PartyEnded, PartyMember,
    PartyMemberChanged, PartyMemberHealth, PartyMemberLeft, PartyNotice, PartyRoles, PartyShare,
    Phase, PickUp, Ping, Place, Placeable, Placeables, Placed, Placement, PointValue, Points,
    PointsChanged, Pong, PostToGuild, Projectile, Provider, ProviderLogin, QuickSlotCleared,
    QuickSlotSet, QuickSlotsSwapped, RaiseSkill, RaiseStatus, ReelIn, Refused, RemoveFriend,
    RemoveFromGuild, RemoveFromParty, RemoveGuildPost, Restart, RideMount, RunSpeed,
    SERVER_MESSAGES, SelectCharacter, SendChat, SendWhisper, ServerMessage, SetGuildMark,
    SetGuildRank, SetLoot, SetMemberRank, SetPartyRole, SetPartyShare, SetQuickSlot, SetRefusals,
    SetShop, SetStart, SetTarget, ShopBuy, ShopClose, ShopGood, ShopOffer, ShopOpened, ShopRefused,
    ShopSell, ShopStock, SignInOptions, SignedIn, SkillGroup, SkillState, Skills, SocketOffer,
    StableOpened, StallClosed, StallGood, StallOffer, StallOpened, StallSetUp, StallSold, Start,
    StartItem, StartSignIn, StoreroomClosed, StoreroomOpened, SwapQuickSlots, TakeBackItem, Talk,
    TargetHealth, TeacherOpened, TicketLogin, Trade, TradeAsked, TradeEnded, TradeItem,
    TradeNotice, TradeSide, TrainMount, Unplace, Unplaced, Upgrade, UpgradeCost, UpgradeOffer,
    UpgradeResult, UseItem, UseItemOnItem, UseItemOnSkill, UseSkill, Wearable, Wearables, Welcome,
    Whisper, WhisperRefused,
};
use m2_protocol::wire::{Deframer, WireError, frame};
use m2_protocol::{DecodeError, EncodeError};
use proptest::prelude::*;

/// The frame limit the vectors use.
const MAX: u32 = 65_536;

fn deframe_one(wire: &[u8]) -> Vec<u8> {
    let mut deframer = Deframer::new(MAX);
    deframer.push(wire);
    let message = deframer.next_frame().unwrap().expect("one whole frame");
    assert_eq!(deframer.buffered(), 0, "bytes left after the frame");
    message
}

fn check_c2s(message: ClientMessage, wire: &[u8]) {
    let framed = frame(&message.to_bytes().unwrap(), MAX);
    assert_eq!(framed.unwrap(), wire, "encode {}", message.name());
    let bytes = deframe_one(wire);
    assert_eq!(ClientMessage::decode(&bytes), Ok(message));
}

fn check_s2c(message: ServerMessage, wire: &[u8]) {
    let framed = frame(&message.to_bytes().unwrap(), MAX);
    assert_eq!(framed.unwrap(), wire, "encode {}", message.name());
    let bytes = deframe_one(wire);
    assert_eq!(ServerMessage::decode(&bytes), Ok(message));
}

fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// A character for the list vectors.
fn hero() -> Character {
    Character {
        slot: 0,
        id: 1,
        name: "Hero".into(),
        class: 0,
        level: 12,
        playtime: 90,
        st: 6,
        ht: 4,
        dx: 3,
        iq: 3,
        body_part: 1001,
        hair_part: 0,
        guild: String::new(),
    }
}

/// `hero()` as on the wire.
const HERO: &[u8] = &[
    0x00, // slot = 0
    0x01, 0x00, 0x00, 0x00, // id = 1
    0x04, 0x00, b'H', b'e', b'r', b'o', // name = "Hero"
    0x00, // class = 0
    0x0C, // level = 12
    0x5A, 0x00, 0x00, 0x00, // playtime = 90
    0x06, // st = 6
    0x04, // ht = 4
    0x03, // dx = 3
    0x03, // iq = 3
    0xE9, 0x03, // body_part = 1001
    0x00, 0x00, // hair_part = 0
    0x00, 0x00, // guild = ""
];

// ---------------------------------------------------------------------------
// Client → server

#[test]
fn hello() {
    let wire = concat(&[
        &[0x11],       // frame length = 17
        &[0x01],       // id = 1
        &[0x03, 0x00], // protocol = 3
        &[0x0C, 0x00], // build: 12 bytes
        b"openm2 0.1.0",
    ]);
    let hello = Hello {
        protocol: 3,
        build: "openm2 0.1.0".into(),
    };
    check_c2s(ClientMessage::Hello(hello), &wire);
}

#[test]
fn pong() {
    check_c2s(ClientMessage::Pong(Pong), &[0x01, 0x02]);
}

#[test]
fn ticket_login() {
    let wire = concat(&[
        &[0x2A],       // frame length = 42
        &[0x04],       // id = 4
        &[0x05, 0x00], // username: 5 bytes
        b"admin",      //
        &[0x20, 0x00], // ticket: 32 bytes
        &[0xAA; 32],   //
    ]);
    let login = TicketLogin {
        username: "admin".into(),
        ticket: vec![0xAA; 32],
    };
    check_c2s(ClientMessage::TicketLogin(login), &wire);
}

#[test]
fn start_sign_in() {
    check_c2s(ClientMessage::StartSignIn(StartSignIn), &[0x01, 0x1B]);
}

#[test]
fn provider_login() {
    let wire = concat(&[
        &[0x5E],       // frame length = 94
        &[0x1C],       // id = 28
        &[0x06, 0x00], // provider: 6 bytes
        b"google",     //
        &[0x05, 0x00], // code: 5 bytes
        b"4/0Ab",      //
        &[0x2B, 0x00], // verifier: 43 bytes
        b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        &[0x1F, 0x00], // redirect: 31 bytes
        b"http://127.0.0.1:52817/callback",
    ]);
    let login = ProviderLogin {
        provider: "google".into(),
        code: "4/0Ab".into(),
        verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into(),
        redirect: "http://127.0.0.1:52817/callback".into(),
    };
    check_c2s(ClientMessage::ProviderLogin(login), &wire);
}

#[test]
fn create_character_with_and_without_an_empire() {
    let wire = concat(&[
        &[0x0B],       // frame length = 11
        &[0x05],       // id = 5
        &[0x01],       // slot = 1
        &[0x04, 0x00], // name: 4 bytes
        b"Hero",       //
        &[0x03],       // class = 3
        &[0x01, 0x02], // empire = Some(2)
    ]);
    let create = CreateCharacter {
        slot: 1,
        name: "Hero".into(),
        class: 3,
        empire: Some(2),
    };
    check_c2s(ClientMessage::CreateCharacter(create.clone()), &wire);
    let wire = concat(&[
        &[0x0A],       // frame length = 10
        &[0x05],       // id = 5
        &[0x01],       // slot = 1
        &[0x04, 0x00], // name: 4 bytes
        b"Hero",       //
        &[0x03],       // class = 3
        &[0x00],       // empire = None
    ]);
    let create = CreateCharacter {
        empire: None,
        ..create
    };
    check_c2s(ClientMessage::CreateCharacter(create), &wire);
}

#[test]
fn select_character() {
    let wire = [
        0x02, // frame length = 2
        0x06, // id = 6
        0x02, // slot = 2
    ];
    check_c2s(
        ClientMessage::SelectCharacter(SelectCharacter { slot: 2 }),
        &wire,
    );
}

#[test]
fn enter_game() {
    check_c2s(ClientMessage::EnterGame(EnterGame), &[0x01, 0x07]);
}

#[test]
fn send_chat() {
    let wire = concat(&[
        &[0x09],       // frame length = 9
        &[0x08],       // id = 8
        &[0x00],       // kind = 0 (talk)
        &[0x05, 0x00], // text: 5 bytes
        b"hello",
    ]);
    let chat = SendChat {
        kind: 0,
        text: "hello".into(),
    };
    check_c2s(ClientMessage::SendChat(chat), &wire);
}

#[test]
fn character_move() {
    let wire = [
        0x11, // frame length = 17
        0x09, // id = 9
        0x01, // kind = 1 (move)
        0x00, // argument = 0
        0x5A, 0x00, // angle = 90
        0xE8, 0x03, 0x00, 0x00, // x = 1000
        0x30, 0xF8, 0xFF, 0xFF, // y = -2000
        0x40, 0xE2, 0x01, 0x00, // time = 123456
    ];
    let moved = CharacterMove {
        kind: 1,
        argument: 0,
        angle: 90,
        x: 1000,
        y: -2000,
        time: 123_456,
    };
    check_c2s(ClientMessage::CharacterMove(moved), &wire);
}

#[test]
fn use_item() {
    let wire = [
        0x04, // frame length = 4
        0x0A, // id = 10
        0x01, // window = 1
        0x5B, 0x00, // slot = 91
    ];
    check_c2s(
        ClientMessage::UseItem(UseItem {
            window: 1,
            slot: 91,
        }),
        &wire,
    );
}

#[test]
fn move_item() {
    let wire = [
        0x08, // frame length = 8
        0x0B, // id = 11
        0x01, // from_window = 1
        0x05, 0x00, // from_slot = 5
        0x01, // to_window = 1
        0x0A, 0x00, // to_slot = 10
        0x03, // count = 3
    ];
    let moved = MoveItem {
        from_window: 1,
        from_slot: 5,
        to_window: 1,
        to_slot: 10,
        count: 3,
    };
    check_c2s(ClientMessage::MoveItem(moved), &wire);
}

#[test]
fn set_quick_slot() {
    let wire = [
        0x04, // frame length = 4
        0x0C, // id = 12
        0x02, // index = 2
        0x01, // kind = 1 (an item)
        0x05, // position = 5
    ];
    let set = SetQuickSlot {
        index: 2,
        kind: 1,
        position: 5,
    };
    check_c2s(ClientMessage::SetQuickSlot(set), &wire);
}

#[test]
fn clear_quick_slot() {
    let wire = [
        0x02, // frame length = 2
        0x0D, // id = 13
        0x02, // index = 2
    ];
    check_c2s(
        ClientMessage::ClearQuickSlot(ClearQuickSlot { index: 2 }),
        &wire,
    );
}

#[test]
fn swap_quick_slots() {
    let wire = [
        0x03, // frame length = 3
        0x0E, // id = 14
        0x01, // first = 1
        0x06, // second = 6
    ];
    let swap = SwapQuickSlots {
        first: 1,
        second: 6,
    };
    check_c2s(ClientMessage::SwapQuickSlots(swap), &wire);
}

#[test]
fn set_target() {
    let wire = [
        0x05, // frame length = 5
        0x0F, // id = 15
        0x04, 0x03, 0x02, 0x01, // vid = 0x01020304
    ];
    check_c2s(
        ClientMessage::SetTarget(SetTarget { vid: 0x0102_0304 }),
        &wire,
    );
}

#[test]
fn hit() {
    let wire = [
        0x06, // frame length = 6
        0x10, // id = 16
        0x07, 0x00, 0x00, 0x00, // vid = 7
        0x03, // skill = 3
    ];
    check_c2s(ClientMessage::Hit(Hit { vid: 7, skill: 3 }), &wire);
}

#[test]
fn pick_up() {
    let wire = [
        0x05, // frame length = 5
        0x11, // id = 17
        0x09, 0x00, 0x00, 0x00, // vid = 9
    ];
    check_c2s(ClientMessage::PickUp(PickUp { vid: 9 }), &wire);
}

#[test]
fn drop_item() {
    let wire = [
        0x05, // frame length = 5
        0x12, // id = 18
        0x01, // window = 1
        0x04, 0x00, // slot = 4
        0x02, // count = 2
    ];
    let drop = DropItem {
        window: 1,
        slot: 4,
        count: 2,
    };
    check_c2s(ClientMessage::DropItem(drop), &wire);
}

#[test]
fn drop_gold() {
    let wire = [
        0x05, // frame length = 5
        0x13, // id = 19
        0xF4, 0x01, 0x00, 0x00, // amount = 500
    ];
    check_c2s(ClientMessage::DropGold(DropGold { amount: 500 }), &wire);
}

#[test]
fn talk() {
    let wire = [
        0x05, // frame length = 5
        0x14, // id = 20
        0x03, 0x00, 0x00, 0x00, // vid = 3
    ];
    check_c2s(ClientMessage::Talk(Talk { vid: 3 }), &wire);
}

#[test]
fn shop_buy() {
    let wire = [
        0x02, // frame length = 2
        0x15, // id = 21
        0x06, // position = 6
    ];
    check_c2s(ClientMessage::ShopBuy(ShopBuy { position: 6 }), &wire);
}

#[test]
fn shop_sell() {
    let wire = [
        0x04, // frame length = 4
        0x16, // id = 22
        0x0C, 0x00, // slot = 12
        0x0A, // count = 10
    ];
    check_c2s(
        ClientMessage::ShopSell(ShopSell {
            slot: 12,
            count: 10,
        }),
        &wire,
    );
}

#[test]
fn shop_close() {
    check_c2s(ClientMessage::ShopClose(ShopClose), &[0x01, 0x17]);
}

#[test]
fn use_skill_with_and_without_a_target() {
    let wire = [
        0x07, // frame length = 7
        0x18, // id = 24
        0x01, // skill = 1
        0x01, 0x05, 0x00, 0x00, 0x00, // target = Some(5)
    ];
    let skill = UseSkill {
        skill: 1,
        target: Some(5),
    };
    check_c2s(ClientMessage::UseSkill(skill), &wire);
    let wire = [
        0x03, // frame length = 3
        0x18, // id = 24
        0x01, // skill = 1
        0x00, // target = None
    ];
    let skill = UseSkill {
        skill: 1,
        target: None,
    };
    check_c2s(ClientMessage::UseSkill(skill), &wire);
}

#[test]
fn raise_skill() {
    let wire = [
        0x02, // frame length = 2
        0x19, // id = 25
        0x03, // skill = 3
    ];
    check_c2s(ClientMessage::RaiseSkill(RaiseSkill { skill: 3 }), &wire);
}

#[test]
fn restart() {
    let wire = [
        0x02, // frame length = 2
        0x1A, // id = 26
        0x01, // town = true
    ];
    check_c2s(ClientMessage::Restart(Restart { town: true }), &wire);
}

#[test]
fn leave_game() {
    let wire = [
        0x01, // frame length = 1
        0x1D, // id = 29
    ];
    check_c2s(ClientMessage::LeaveGame(LeaveGame), &wire);
}

#[test]
fn raise_status() {
    let wire = [
        0x02, // frame length = 2
        0x1E, // id = 30
        0x0D, // point = 13 (vitality)
    ];
    check_c2s(ClientMessage::RaiseStatus(RaiseStatus { point: 13 }), &wire);
}

#[test]
fn learn_skill_group() {
    let wire = [
        0x05, // frame length = 5
        0x1F, // id = 31
        0x2A, 0x00, 0x00, 0x00, // vid = 42
    ];
    check_c2s(
        ClientMessage::LearnSkillGroup(LearnSkillGroup { vid: 42 }),
        &wire,
    );
}

#[test]
fn use_item_on_skill() {
    let wire = [
        0x04, // frame length = 4
        0x20, // id = 32
        0x2D, 0x00, // slot = 45
        0x1F, // skill = 31
    ];
    check_c2s(
        ClientMessage::UseItemOnSkill(UseItemOnSkill {
            slot: 45,
            skill: 31,
        }),
        &wire,
    );
}

#[test]
fn send_whisper() {
    let wire = concat(&[
        &[0x0A],       // frame length = 10
        &[0x21],       // id = 33
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x02, 0x00], // text: 2 bytes
        b"hi",
    ]);
    let whisper = SendWhisper {
        name: "Bob".into(),
        text: "hi".into(),
    };
    check_c2s(ClientMessage::SendWhisper(whisper), &wire);
}

#[test]
fn ask_friend() {
    let wire = concat(&[
        &[0x06],       // frame length = 6
        &[0x22],       // id = 34
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
    ]);
    let ask = AskFriend { name: "Bob".into() };
    check_c2s(ClientMessage::AskFriend(ask), &wire);
}

#[test]
fn answer_friend() {
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x23],       // id = 35
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x01], // accept = true
    ]);
    let answer = AnswerFriend {
        name: "Ann".into(),
        accept: true,
    };
    check_c2s(ClientMessage::AnswerFriend(answer), &wire);
}

#[test]
fn remove_friend() {
    let wire = concat(&[
        &[0x06],       // frame length = 6
        &[0x24],       // id = 36
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
    ]);
    let remove = RemoveFriend { name: "Bob".into() };
    check_c2s(ClientMessage::RemoveFriend(remove), &wire);
}

#[test]
fn ride_mount() {
    let wire = concat(&[
        &[0x02], // frame length = 2
        &[0x25], // id = 37
        &[0x01], // ride = true
    ]);
    check_c2s(ClientMessage::RideMount(RideMount { ride: true }), &wire);
}

#[test]
fn train_mount() {
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x26],                   // id = 38
        &[0xE9, 0x03, 0x00, 0x00], // vid = 1001
    ]);
    check_c2s(ClientMessage::TrainMount(TrainMount { vid: 1001 }), &wire);
}

#[test]
fn give_item() {
    let wire = concat(&[
        &[0x07],                   // frame length = 7
        &[0x27],                   // id = 39
        &[0xE9, 0x03, 0x00, 0x00], // vid = 1001
        &[0x0C, 0x00],             // slot = 12
    ]);
    check_c2s(
        ClientMessage::GiveItem(GiveItem {
            vid: 1001,
            slot: 12,
        }),
        &wire,
    );
}

#[test]
fn use_item_on_item() {
    let wire = [
        0x05, // frame length = 5
        0x28, // id = 40
        0x03, 0x00, // slot = 3
        0x0C, 0x00, // onto = 12
    ];
    check_c2s(
        ClientMessage::UseItemOnItem(UseItemOnItem { slot: 3, onto: 12 }),
        &wire,
    );
}

#[test]
fn change_sockets() {
    let wire = [
        0x0D, // frame length = 13
        0x34, // id = 52
        0x03, 0x00, // slot = 3
        0x6B, 0x09, 0x00, 0x00, // used = 2411
        0x0C, 0x00, // onto = 12
        0x61, 0x09, 0x00, 0x00, // vnum = 2401
    ];
    check_c2s(
        ClientMessage::ChangeSockets(ChangeSockets {
            slot: 3,
            used: 2411,
            onto: 12,
            vnum: 2401,
        }),
        &wire,
    );
}

#[test]
fn change_bonuses() {
    let wire = [
        0x0D, // frame length = 13
        0x56, // id = 86
        0x03, 0x00, // slot = 3
        0x6B, 0x09, 0x00, 0x00, // used = 2411
        0x0C, 0x00, // onto = 12
        0x61, 0x09, 0x00, 0x00, // vnum = 2401
    ];
    check_c2s(
        ClientMessage::ChangeBonuses(ChangeBonuses {
            slot: 3,
            used: 2411,
            onto: 12,
            vnum: 2401,
        }),
        &wire,
    );
}

#[test]
fn upgrade() {
    // At a smith.
    let wire = concat(&[
        &[0x0D],                         // frame length = 13
        &[0x29],                         // id = 41
        &[0x01, 0xE9, 0x03, 0x00, 0x00], // smith = Some(1001)
        &[0x00],                         // scroll = None
        &[0x0C, 0x00],                   // slot = 12
        &[0xFD, 0x08, 0x00, 0x00],       // vnum = 2301
    ]);
    let upgrade = Upgrade {
        smith: Some(1001),
        scroll: None,
        slot: 12,
        vnum: 2301,
    };
    check_c2s(ClientMessage::Upgrade(upgrade), &wire);
    // With a scroll.
    let wire = concat(&[
        &[0x0B],                   // frame length = 11
        &[0x29],                   // id = 41
        &[0x00],                   // smith = None
        &[0x01, 0x03, 0x00],       // scroll = Some(3)
        &[0x0C, 0x00],             // slot = 12
        &[0xFD, 0x08, 0x00, 0x00], // vnum = 2301
    ]);
    let upgrade = Upgrade {
        smith: None,
        scroll: Some(3),
        slot: 12,
        vnum: 2301,
    };
    check_c2s(ClientMessage::Upgrade(upgrade), &wire);
}

// ---------------------------------------------------------------------------
// Server → client

#[test]
fn welcome() {
    let wire = concat(&[
        &[0x18],       // frame length = 24
        &[0x01],       // id = 1
        &[0x01, 0x00], // protocol = 1
        &[0x13, 0x00], // server: 19 bytes
        b"openm2-server 0.1.0",
    ]);
    let welcome = Welcome {
        protocol: 1,
        server: "openm2-server 0.1.0".into(),
    };
    check_s2c(ServerMessage::Welcome(welcome), &wire);
}

#[test]
fn refused() {
    let wire = concat(&[
        &[0x16],       // frame length = 22
        &[0x02],       // id = 2
        &[0x01],       // reason = 1 (another version)
        &[0x01, 0x00], // oldest = 1
        &[0x02, 0x00], // newest = 2
        &[0x0E, 0x00], // text: 14 bytes
        b"Update openm2.",
    ]);
    let refused = Refused {
        reason: 1,
        oldest: 1,
        newest: 2,
        text: "Update openm2.".into(),
    };
    check_s2c(ServerMessage::Refused(refused), &wire);
}

#[test]
fn ping() {
    check_s2c(ServerMessage::Ping(Ping), &[0x01, 0x03]);
}

#[test]
fn phase() {
    let wire = [
        0x02, // frame length = 2
        0x04, // id = 4
        0x02, // phase = 2 (loading)
    ];
    check_s2c(ServerMessage::Phase(Phase { phase: 2 }), &wire);
}

#[test]
fn login_refused() {
    let wire = [
        0x02, // frame length = 2
        0x06, // id = 6
        0x06, // reason = 6 (the provider did not confirm the sign-in)
    ];
    check_s2c(
        ServerMessage::LoginRefused(LoginRefused { reason: 6 }),
        &wire,
    );
    check_s2c(
        ServerMessage::LoginRefused(LoginRefused { reason: 8 }),
        &[
            0x02, // frame length = 2
            0x06, // id = 6
            0x08, // reason = 8 (the server did not accept this device's key)
        ],
    );
}

#[test]
fn empire() {
    let wire = [
        0x02, // frame length = 2
        0x07, // id = 7
        0x02, // empire = 2
    ];
    check_s2c(ServerMessage::Empire(Empire { empire: 2 }), &wire);
}

#[test]
fn character_list() {
    let wire = concat(&[
        &[0x1E],       // frame length = 30
        &[0x08],       // id = 8
        &[0x01, 0x00], // characters: 1
        HERO,          // the character
    ]);
    let list = CharacterList {
        characters: vec![hero()],
    };
    check_s2c(ServerMessage::CharacterList(list), &wire);
}

#[test]
fn character_created() {
    let wire = concat(&[
        &[0x1B], // frame length = 27
        &[0x09], // id = 9
        &[
            0x01, // slot = 1
            0x02, 0x00, 0x00, 0x00, // id = 2
            0x03, 0x00, b'A', b'n', b'n', // name = "Ann"
            0x01, // class = 1
            0x01, // level = 1
            0x00, 0x00, 0x00, 0x00, // playtime = 0
            0x04, // st = 4
            0x05, // ht = 5
            0x06, // dx = 6
            0x03, // iq = 3
            0x00, 0x00, // body_part = 0
            0x00, 0x00, // hair_part = 0
            0x00, 0x00, // guild = ""
        ],
    ]);
    let character = Character {
        slot: 1,
        id: 2,
        name: "Ann".into(),
        class: 1,
        level: 1,
        playtime: 0,
        st: 4,
        ht: 5,
        dx: 6,
        iq: 3,
        body_part: 0,
        hair_part: 0,
        guild: String::new(),
    };
    check_s2c(
        ServerMessage::CharacterCreated(CharacterCreated { character }),
        &wire,
    );
}

#[test]
fn character_create_failed() {
    let wire = [
        0x02, // frame length = 2
        0x0A, // id = 10
        0x00, // reason = 0 (the name is taken)
    ];
    check_s2c(
        ServerMessage::CharacterCreateFailed(CharacterCreateFailed { reason: 0 }),
        &wire,
    );
}

#[test]
fn main_character() {
    let wire = concat(&[
        &[0x1E],                   // frame length = 30
        &[0x0B],                   // id = 11
        &[0x10, 0x00, 0x00, 0x00], // vid = 16
        &[0x00],                   // class = 0
        &[0x04, 0x00],             // name: 4 bytes
        b"Hero",                   //
        &[0x18, 0x73, 0x01, 0x00], // x = 95000
        &[0x48, 0xEE, 0x00, 0x00], // y = 61000
        &[0x00, 0x00, 0x00, 0x00], // z = 0
        &[0x01],                   // empire = 1
        &[0x00],                   // skill_group = 0
        &[0xC2, 0x01, 0x00, 0x00], // run_speed = 450
    ]);
    let main = MainCharacter {
        vid: 16,
        class: 0,
        name: "Hero".into(),
        x: 95_000,
        y: 61_000,
        z: 0,
        empire: 1,
        skill_group: 0,
        run_speed: 450,
    };
    check_s2c(ServerMessage::MainCharacter(main), &wire);
}

#[test]
fn game_time() {
    let wire = [
        0x05, // frame length = 5
        0x0C, // id = 12
        0x40, 0x42, 0x0F, 0x00, // time = 1000000
    ];
    check_s2c(ServerMessage::GameTime(GameTime { time: 1_000_000 }), &wire);
}

#[test]
fn channel() {
    let wire = [
        0x02, // frame length = 2
        0x0D, // id = 13
        0x01, // channel = 1
    ];
    check_s2c(ServerMessage::Channel(Channel { channel: 1 }), &wire);
}

#[test]
fn chat() {
    let wire = concat(&[
        &[0x11],                   // frame length = 17
        &[0x0E],                   // id = 14
        &[0x00],                   // kind = 0 (talk)
        &[0x10, 0x00, 0x00, 0x00], // vid = 16
        &[0x01],                   // empire = 1
        &[0x08, 0x00],             // text: 8 bytes
        b"Hero: hi",
    ]);
    let chat = Chat {
        kind: 0,
        vid: 16,
        empire: 1,
        text: "Hero: hi".into(),
    };
    check_s2c(ServerMessage::Chat(chat), &wire);
}

#[test]
fn entity_spawn() {
    let wire = [
        0x21, // frame length = 33
        0x0F, // id = 15
        0x20, 0x00, 0x00, 0x00, // vid = 32
        0xB4, 0x00, // angle = 180
        0xE8, 0x03, 0x00, 0x00, // x = 1000
        0xD0, 0x07, 0x00, 0x00, // y = 2000
        0x00, 0x00, 0x00, 0x00, // z = 0
        0x00, // kind = 0 (monster)
        0xE9, 0x03, // race = 1001
        0x64, // move_speed = 100
        0x64, // attack_speed = 100
        0x00, // state = 0
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // affects = 0
    ];
    let spawn = EntitySpawn {
        vid: 32,
        angle: 180,
        x: 1000,
        y: 2000,
        z: 0,
        kind: 0,
        race: 1001,
        move_speed: 100,
        attack_speed: 100,
        state: 0,
        affects: 0,
    };
    check_s2c(ServerMessage::EntitySpawn(spawn), &wire);
}

#[test]
fn entity_remove() {
    let wire = [
        0x05, // frame length = 5
        0x10, // id = 16
        0x20, 0x00, 0x00, 0x00, // vid = 32
    ];
    check_s2c(ServerMessage::EntityRemove(EntityRemove { vid: 32 }), &wire);
}

#[test]
fn entity_move() {
    let wire = [
        0x15, // frame length = 21
        0x11, // id = 17
        0x20, 0x00, 0x00, 0x00, // vid = 32
        0x01, // kind = 1 (move)
        0x00, // argument = 0
        0x0E, 0x01, // angle = 270
        0xDC, 0x05, 0x00, 0x00, // x = 1500
        0xD0, 0x07, 0x00, 0x00, // y = 2000
        0xB0, 0x04, 0x00, 0x00, // duration = 1200
    ];
    let moved = EntityMove {
        vid: 32,
        kind: 1,
        argument: 0,
        angle: 270,
        x: 1500,
        y: 2000,
        duration: 1200,
    };
    check_s2c(ServerMessage::EntityMove(moved), &wire);
}

#[test]
fn entity_died() {
    let wire = [
        0x05, // frame length = 5
        0x12, // id = 18
        0x20, 0x00, 0x00, 0x00, // vid = 32
    ];
    check_s2c(ServerMessage::EntityDied(EntityDied { vid: 32 }), &wire);
}

#[test]
fn entity_update() {
    let wire = [
        0x1C, // frame length = 28
        0x13, // id = 19
        0x10, 0x00, 0x00, 0x00, // vid = 16
        0xE9, 0x03, 0xD1, 0x07, 0x00, 0x00, 0x01, 0x00, // parts = [1001, 2001, 0, 1]
        0x6E, // move_speed = 110
        0x64, // attack_speed = 100
        0x00, // state = 0
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // affects = 0
        0x00, 0x00, 0x00, 0x00, // guild = 0
    ];
    let update = EntityUpdate {
        vid: 16,
        parts: [1001, 2001, 0, 1],
        move_speed: 110,
        attack_speed: 100,
        state: 0,
        affects: 0,
        guild: 0,
    };
    check_s2c(ServerMessage::EntityUpdate(update), &wire);
}

#[test]
fn entity_info() {
    let wire = concat(&[
        &[0x19],                                           // frame length = 25
        &[0x14],                                           // id = 20
        &[0x10, 0x00, 0x00, 0x00],                         // vid = 16
        &[0x04, 0x00],                                     // name: 4 bytes
        b"Hero",                                           //
        &[0xE9, 0x03, 0xD1, 0x07, 0x00, 0x00, 0x01, 0x00], // parts = [1001, 2001, 0, 1]
        &[0x01],                                           // empire = 1
        &[0x00, 0x00, 0x00, 0x00],                         // guild = 0
        &[0x0C],                                           // level = 12
    ]);
    let info = EntityInfo {
        vid: 16,
        name: "Hero".into(),
        parts: [1001, 2001, 0, 1],
        empire: 1,
        guild: 0,
        level: 12,
    };
    check_s2c(ServerMessage::EntityInfo(info), &wire);
}

#[test]
fn target_health() {
    let wire = [
        0x06, // frame length = 6
        0x15, // id = 21
        0x20, 0x00, 0x00, 0x00, // vid = 32
        0x4B, // percent = 75
    ];
    let health = TargetHealth {
        vid: 32,
        percent: 75,
    };
    check_s2c(ServerMessage::TargetHealth(health), &wire);
}

#[test]
fn damage() {
    let wire = [
        0x0A, // frame length = 10
        0x16, // id = 22
        0x20, 0x00, 0x00, 0x00, // vid = 32
        0x01, // flags = 1 (normal)
        0x2A, 0x00, 0x00, 0x00, // amount = 42
    ];
    let damage = Damage {
        vid: 32,
        flags: 1,
        amount: 42,
    };
    check_s2c(ServerMessage::Damage(damage), &wire);
}

#[test]
fn points() {
    let wire = [
        0x12, // frame length = 18
        0x17, // id = 23
        0x03, 0x00, // points: 3
        0x01, 0x0C, 0x00, 0x00, 0x00, // level = 12
        0x05, 0xC2, 0x01, 0x00, 0x00, // health = 450
        0x0B, 0x64, 0x00, 0x00, 0x00, // gold = 100
    ];
    let points = Points {
        points: vec![
            PointValue {
                point: 1,
                value: 12,
            },
            PointValue {
                point: 5,
                value: 450,
            },
            PointValue {
                point: 11,
                value: 100,
            },
        ],
    };
    check_s2c(ServerMessage::Points(points), &wire);
}

#[test]
fn points_changed() {
    // A bite: health only, 9 bytes on the wire.
    let wire = [
        0x08, // frame length = 8
        0x18, // id = 24
        0x01, 0x00, // points: 1
        0x05, 0xAE, 0x01, 0x00, 0x00, // health = 430
    ];
    let points = PointsChanged {
        points: vec![PointValue {
            point: 5,
            value: 430,
        }],
    };
    check_s2c(ServerMessage::PointsChanged(points), &wire);
}

#[test]
fn item_set() {
    let wire = [
        0x22, // frame length = 34
        0x19, // id = 25
        0x01, // window = 1
        0x00, 0x00, // slot = 0
        0xE9, 0x03, 0x00, 0x00, // vnum = 1001
        0x01, // count = 1
        0x00, 0x00, 0x00, 0x00, // flags = 0
        0x00, 0x00, 0x00, 0x00, // anti_flags = 0
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, // sockets = [0; 3]
        0x01, 0x00, // bonuses: 1
        0x01, 0x32, 0x00, // kind 1, value 50
    ];
    let item = ItemSet {
        window: 1,
        slot: 0,
        vnum: 1001,
        count: 1,
        flags: 0,
        anti_flags: 0,
        sockets: [0; 3],
        bonuses: vec![ItemBonus { kind: 1, value: 50 }],
    };
    check_s2c(ServerMessage::ItemSet(item), &wire);
}

#[test]
fn ground_item_add() {
    let wire = [
        0x11, // frame length = 17
        0x1A, // id = 26
        0x30, 0x00, 0x00, 0x00, // vid = 48
        0x01, 0x00, 0x00, 0x00, // vnum = 1 (gold)
        0xB0, 0x04, 0x00, 0x00, // x = 1200
        0x34, 0x08, 0x00, 0x00, // y = 2100
    ];
    let item = GroundItemAdd {
        vid: 48,
        vnum: 1,
        x: 1200,
        y: 2100,
    };
    check_s2c(ServerMessage::GroundItemAdd(item), &wire);
}

#[test]
fn ground_item_remove() {
    let wire = [
        0x05, // frame length = 5
        0x1B, // id = 27
        0x30, 0x00, 0x00, 0x00, // vid = 48
    ];
    check_s2c(
        ServerMessage::GroundItemRemove(GroundItemRemove { vid: 48 }),
        &wire,
    );
}

#[test]
fn item_ownership() {
    let wire = concat(&[
        &[0x0B],                   // frame length = 11
        &[0x1C],                   // id = 28
        &[0x30, 0x00, 0x00, 0x00], // vid = 48
        &[0x04, 0x00],             // owner: 4 bytes
        b"Hero",
    ]);
    let owner = ItemOwnership {
        vid: 48,
        owner: "Hero".into(),
    };
    check_s2c(ServerMessage::ItemOwnership(owner), &wire);
}

#[test]
fn shop_opened() {
    let wire = [
        0x1B, // frame length = 27
        0x1D, // id = 29
        0x03, 0x00, 0x00, 0x00, // vid = 3
        0x02, 0x00, // goods: 2
        0x00, // position = 0
        0xE9, 0x03, 0x00, 0x00, // vnum = 1001
        0x3C, 0x00, 0x00, 0x00, // price = 60
        0x01, // count = 1
        0x05, // position = 5
        0xEA, 0x03, 0x00, 0x00, // vnum = 1002
        0x28, 0x00, 0x00, 0x00, // price = 40
        0x0A, // count = 10
    ];
    let shop = ShopOpened {
        vid: 3,
        goods: vec![
            ShopGood {
                position: 0,
                vnum: 1001,
                price: 60,
                count: 1,
            },
            ShopGood {
                position: 5,
                vnum: 1002,
                price: 40,
                count: 10,
            },
        ],
    };
    check_s2c(ServerMessage::ShopOpened(shop), &wire);
}

#[test]
fn shop_refused() {
    let wire = [
        0x02, // frame length = 2
        0x1E, // id = 30
        0x02, // reason = 2 (no room)
    ];
    check_s2c(ServerMessage::ShopRefused(ShopRefused { reason: 2 }), &wire);
}

#[test]
fn quick_slot_set() {
    let wire = [
        0x04, // frame length = 4
        0x1F, // id = 31
        0x00, // index = 0
        0x02, // kind = 2 (a skill)
        0x01, // position = 1
    ];
    let set = QuickSlotSet {
        index: 0,
        kind: 2,
        position: 1,
    };
    check_s2c(ServerMessage::QuickSlotSet(set), &wire);
}

#[test]
fn quick_slot_cleared() {
    let wire = [
        0x02, // frame length = 2
        0x20, // id = 32
        0x00, // index = 0
    ];
    check_s2c(
        ServerMessage::QuickSlotCleared(QuickSlotCleared { index: 0 }),
        &wire,
    );
}

#[test]
fn quick_slots_swapped() {
    let wire = [
        0x03, // frame length = 3
        0x21, // id = 33
        0x00, // first = 0
        0x03, // second = 3
    ];
    let swapped = QuickSlotsSwapped {
        first: 0,
        second: 3,
    };
    check_s2c(ServerMessage::QuickSlotsSwapped(swapped), &wire);
}

#[test]
fn skills() {
    let wire = [
        0x0A, // frame length = 10
        0x22, // id = 34
        0x01, 0x00, // skills: 1
        0x01, // skill = 1
        0x14, // level = 20 (M1)
        0x01, // grade = 1 (master)
        0x00, 0x00, 0x00, 0x00, // next_read = 0
    ];
    let skills = Skills {
        skills: vec![SkillState {
            skill: 1,
            level: 20,
            grade: 1,
            next_read: 0,
        }],
    };
    check_s2c(ServerMessage::Skills(skills), &wire);
}

#[test]
fn skill_group() {
    let wire = [
        0x02, // frame length = 2
        0x23, // id = 35
        0x01, // group = 1
    ];
    check_s2c(ServerMessage::SkillGroup(SkillGroup { group: 1 }), &wire);
}

#[test]
fn sign_in_options() {
    let wire = concat(&[
        &[0x73],       // frame length = 115
        &[0x24],       // id = 36
        &[0x01, 0x00], // providers: 1
        &[0x06, 0x00], //   id: 6 bytes
        b"google",     //
        &[0x06, 0x00], //   name: 6 bytes
        b"Google",     //
        &[0x2C, 0x00], //   authorize: 44 bytes
        b"https://accounts.google.com/o/oauth2/v2/auth",
        &[0x0D, 0x00], //   client_id: 13 bytes
        b"openm2-client",
        &[0x20, 0x00], // nonce: 32 bytes
        b"0123456789abcdef0123456789abcdef",
        &[0x01], // key_sign_in = true
    ]);
    let options = SignInOptions {
        providers: vec![Provider {
            id: "google".into(),
            name: "Google".into(),
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            client_id: "openm2-client".into(),
        }],
        nonce: "0123456789abcdef0123456789abcdef".into(),
        key_sign_in: true,
    };
    check_s2c(ServerMessage::SignInOptions(options), &wire);
    // A server without a way in.
    let none = SignInOptions {
        providers: Vec::new(),
        nonce: String::new(),
        key_sign_in: false,
    };
    check_s2c(
        ServerMessage::SignInOptions(none),
        &[
            0x06, // frame length = 6
            0x24, // id = 36
            0x00, 0x00, // providers: 0
            0x00, 0x00, // nonce = ""
            0x00, // key_sign_in = false
        ],
    );
    // A server that takes only devices' keys.
    let keys = SignInOptions {
        providers: Vec::new(),
        nonce: "0123456789abcdef0123456789abcdef".into(),
        key_sign_in: true,
    };
    let wire = concat(&[
        &[0x26],       // frame length = 38
        &[0x24],       // id = 36
        &[0x00, 0x00], // providers: 0
        &[0x20, 0x00], // nonce: 32 bytes
        b"0123456789abcdef0123456789abcdef",
        &[0x01], // key_sign_in = true
    ]);
    check_s2c(ServerMessage::SignInOptions(keys), &wire);
}

#[test]
fn signed_in() {
    let wire = concat(&[
        &[0x39],       // frame length = 57
        &[0x25],       // id = 37
        &[0x14, 0x00], // account: 20 bytes
        b"google:2fh4kq7m3xw9a",
        &[0x20, 0x00], // ticket: 32 bytes
        &[0xAB; 32],   //
    ]);
    let signed_in = SignedIn {
        account: "google:2fh4kq7m3xw9a".into(),
        ticket: vec![0xAB; 32],
    };
    check_s2c(ServerMessage::SignedIn(signed_in), &wire);
}

#[test]
fn move_refused() {
    let wire = concat(&[
        &[0x09],                   // frame length = 9
        &[0x26],                   // id = 38
        &[0x18, 0x73, 0x01, 0x00], // x = 95000
        &[0xB8, 0x11, 0xFF, 0xFF], // y = -61000
    ]);
    let refused = MoveRefused {
        x: 95_000,
        y: -61_000,
    };
    check_s2c(ServerMessage::MoveRefused(refused), &wire);
}

#[test]
fn projectile() {
    let wire = concat(&[
        &[0x11],                   // frame length = 17
        &[0x27],                   // id = 39
        &[0x07, 0x00, 0x00, 0x00], // shooter = 7
        &[0x2A, 0x00, 0x00, 0x00], // target = 42
        &[0x18, 0x73, 0x01, 0x00], // x = 95000
        &[0xB8, 0x11, 0xFF, 0xFF], // y = -61000
    ]);
    let shot = Projectile {
        shooter: 7,
        target: 42,
        x: 95_000,
        y: -61_000,
    };
    check_s2c(ServerMessage::Projectile(shot), &wire);
}

#[test]
fn teacher_opened() {
    let wire = concat(&[
        &[0x08],                   // frame length = 8
        &[0x28],                   // id = 40
        &[0x07, 0x00, 0x00, 0x00], // vid = 7
        &[0x02],                   // job = 2 (sura)
        &[0x01],                   // group = 1
        &[0x05],                   // level = 5
    ]);
    let opened = TeacherOpened {
        vid: 7,
        job: 2,
        group: 1,
        level: 5,
    };
    check_s2c(ServerMessage::TeacherOpened(opened), &wire);
}

#[test]
fn choose_skill() {
    let wire = [
        0x07, // frame length = 7
        0x29, // id = 41
        0x03, 0x00, // slot = 3
        0x02, 0x00, // skills: 2
        0x01, // skill 1
        0x05, // skill 5
    ];
    let choose = ChooseSkill {
        slot: 3,
        skills: vec![1, 5],
    };
    check_s2c(ServerMessage::ChooseSkill(choose), &wire);
}

#[test]
fn whisper() {
    let wire = concat(&[
        &[0x0E],       // frame length = 14
        &[0x2A],       // id = 42
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x00],       // mine = false: Ann whispered to us
        &[0x05, 0x00], // text: 5 bytes
        b"hello",
    ]);
    let whisper = Whisper {
        name: "Ann".into(),
        mine: false,
        text: "hello".into(),
    };
    check_s2c(ServerMessage::Whisper(whisper), &wire);
}

#[test]
fn whisper_refused() {
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x2B],       // id = 43
        &[0x03, 0x00], // name: 3 bytes
        b"zed",
        &[0x01], // reason = 1 (nobody of that name in the game)
    ]);
    let refused = WhisperRefused {
        name: "zed".into(),
        reason: 1,
    };
    check_s2c(ServerMessage::WhisperRefused(refused), &wire);
}

#[test]
fn friends() {
    let wire = concat(&[
        &[0x0F],       // frame length = 15
        &[0x2C],       // id = 44
        &[0x02, 0x00], // friends: 2
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x01],       // online = true
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x00], // online = false
    ]);
    let friends = Friends {
        friends: vec![
            Friend {
                name: "Ann".into(),
                online: true,
            },
            Friend {
                name: "Bob".into(),
                online: false,
            },
        ],
    };
    check_s2c(ServerMessage::Friends(friends), &wire);
}

#[test]
fn friend_changed() {
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x2D],       // id = 45
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x02], // status = 2 (in the game)
    ]);
    let changed = FriendChanged {
        name: "Ann".into(),
        status: 2,
    };
    check_s2c(ServerMessage::FriendChanged(changed), &wire);
}

#[test]
fn friend_asked() {
    let wire = concat(&[
        &[0x06],       // frame length = 6
        &[0x2E],       // id = 46
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
    ]);
    let asked = FriendAsked { name: "Ann".into() };
    check_s2c(ServerMessage::FriendAsked(asked), &wire);
}

#[test]
fn friend_notice() {
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x2F],       // id = 47
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x07], // notice = 7 (declined)
    ]);
    let notice = FriendNotice {
        name: "Ann".into(),
        notice: 7,
    };
    check_s2c(ServerMessage::FriendNotice(notice), &wire);
}

#[test]
fn entity_mount() {
    let wire = concat(&[
        &[0x07],                   // frame length = 7
        &[0x30],                   // id = 48
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
        &[0xB1, 0x04],             // look = 1201
    ]);
    let mount = EntityMount {
        vid: 10_000,
        look: 1201,
    };
    check_s2c(ServerMessage::EntityMount(mount), &wire);
}

#[test]
fn mount_state() {
    let wire = concat(&[
        &[0x13],                         // frame length = 19
        &[0x31],                         // id = 49
        &[0x02],                         // level = 2
        &[0x01],                         // grade = 1
        &[0xB1, 0x04],                   // look = 1201
        &[0x4B, 0x00],                   // stamina = 75
        &[0x78, 0x00],                   // most = 120
        &[0x18, 0x00],                   // ride_from = 24
        &[0x01],                         // fights = true
        &[0x00],                         // skills = false
        &[0x03],                         // skill_points = 3
        &[0x01, 0x11, 0x27, 0x00, 0x00], // summoned = Some(10001)
    ]);
    let state = MountState {
        level: 2,
        grade: 1,
        look: 1201,
        stamina: 75,
        most: 120,
        ride_from: 24,
        fights: true,
        skills: false,
        skill_points: 3,
        summoned: Some(10_001),
    };
    check_s2c(ServerMessage::MountState(state), &wire);
}

#[test]
fn run_speed() {
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x32],                   // id = 50
        &[0x80, 0x02, 0x00, 0x00], // run_speed = 640
    ]);
    check_s2c(ServerMessage::RunSpeed(RunSpeed { run_speed: 640 }), &wire);
}

#[test]
fn stable_opened() {
    let wire = concat(&[
        &[0x1A],                   // frame length = 26
        &[0x33],                   // id = 51
        &[0xD1, 0x07, 0x00, 0x00], // vid = 2001
        &[0x01],                   // next = Some(
        &[0x03],                   //   level = 3
        &[0x02],                   //   grade = 2
        &[0xB2, 0x04],             //   look = 1202
        &[0xDC],                   //   move_speed = 220
        &[0x96, 0x00],             //   stamina = 150
        &[0x14],                   //   rider_level = 20
        &[0x88, 0x13, 0x00, 0x00], //   gold = 5000
        &[0x01, 0x00],             //   items: 1
        &[0x4E, 0x04, 0x00, 0x00], //     vnum = 1102
        &[0x02],                   //     count = 2
        &[0x01],                   //   skill_points = 1)
    ]);
    let opened = StableOpened {
        vid: 2001,
        next: Some(MountOffer {
            level: 3,
            grade: 2,
            look: 1202,
            move_speed: 220,
            stamina: 150,
            rider_level: 20,
            gold: 5000,
            items: vec![MountCost {
                vnum: 1102,
                count: 2,
            }],
            skill_points: 1,
        }),
    };
    check_s2c(ServerMessage::StableOpened(opened), &wire);
    // At the last level: nothing to train to.
    let wire = concat(&[
        &[0x06],                   // frame length = 6
        &[0x33],                   // id = 51
        &[0xD1, 0x07, 0x00, 0x00], // vid = 2001
        &[0x00],                   // next = None
    ]);
    let opened = StableOpened {
        vid: 2001,
        next: None,
    };
    check_s2c(ServerMessage::StableOpened(opened), &wire);
}

#[test]
fn upgrade_offer() {
    let wire = concat(&[
        &[0x1E],                         // frame length = 30
        &[0x35],                         // id = 53
        &[0x01, 0xE9, 0x03, 0x00, 0x00], // smith = Some(1001)
        &[0x00],                         // scroll = None
        &[0x0C, 0x00],                   // slot = 12
        &[0xFD, 0x08, 0x00, 0x00],       // vnum = 2301
        &[0xFE, 0x08, 0x00, 0x00],       // next = 2302
        &[0xB0, 0x04, 0x00, 0x00],       // gold = 1200
        &[0x01, 0x00],                   // items: 1
        &[0x07, 0x09, 0x00, 0x00],       //   vnum = 2311
        &[0x02],                         //   count = 2
        &[0x32],                         // chance = 50
        &[0x00],                         // on_fail = 0 (the item is gone)
    ]);
    let offer = UpgradeOffer {
        smith: Some(1001),
        scroll: None,
        slot: 12,
        vnum: 2301,
        next: 2302,
        gold: 1200,
        items: vec![UpgradeCost {
            vnum: 2311,
            count: 2,
        }],
        chance: 50,
        on_fail: 0,
    };
    check_s2c(ServerMessage::UpgradeOffer(offer), &wire);
}

#[test]
fn socket_offer() {
    let wire = concat(&[
        &[0x1B],                   // frame length = 27
        &[0x45],                   // id = 69
        &[0x00],                   // work = 0 (a stone goes in)
        &[0x03, 0x00],             // slot = 3
        &[0x6B, 0x09, 0x00, 0x00], // used = 2411
        &[0x0C, 0x00],             // onto = 12
        &[0x61, 0x09, 0x00, 0x00], // vnum = 2401
        &[0x6B, 0x09, 0x00, 0x00], // sockets: 2411 in the first
        &[0x01, 0x00, 0x00, 0x00], //   the second free
        &[0x00, 0x00, 0x00, 0x00], //   no third
        &[0x1E],                   // chance = 30
    ]);
    let offer = SocketOffer {
        work: 0,
        slot: 3,
        used: 2411,
        onto: 12,
        vnum: 2401,
        sockets: [2411, 1, 0],
        chance: 30,
    };
    check_s2c(ServerMessage::SocketOffer(offer), &wire);
}

#[test]
fn bonus_offer() {
    let wire = [
        0x10, // frame length = 16
        0x68, // id = 104
        0x02, // work = 2 (it changes them all)
        0x03, 0x00, // slot = 3
        0x6B, 0x09, 0x00, 0x00, // used = 2411
        0x0C, 0x00, // onto = 12
        0x61, 0x09, 0x00, 0x00, // vnum = 2401
        0x64, // chance = 100
        0x01, // last = 1 (it worked)
    ];
    let offer = BonusOffer {
        work: 2,
        slot: 3,
        used: 2411,
        onto: 12,
        vnum: 2401,
        chance: 100,
        last: 1,
    };
    check_s2c(ServerMessage::BonusOffer(offer), &wire);
}

#[test]
fn upgrade_result() {
    let wire = concat(&[
        &[0x04],       // length = 4
        &[0x44],       // id = 68
        &[0x07, 0x00], // slot = 7
        &[0x01],       // worked
    ]);
    let result = UpgradeResult {
        slot: 7,
        worked: true,
    };
    check_s2c(ServerMessage::UpgradeResult(result), &wire);
}

#[test]
fn flight() {
    let wire = [
        0x0A, // frame length = 10
        0x36, // id = 54
        0x00, // kind = 0 (experience)
        0x07, 0x00, 0x00, 0x00, // from = 7
        0x2A, 0x00, 0x00, 0x00, // to = 42
    ];
    let flight = Flight {
        kind: 0,
        from: 7,
        to: 42,
    };
    check_s2c(ServerMessage::Flight(flight), &wire);
}

#[test]
fn entity_pushed() {
    let wire = concat(&[
        &[0x16],                   // frame length = 22
        &[0x43],                   // id = 67
        &[0x2A, 0x00, 0x00, 0x00], // vid = 42
        &[0x18, 0x73, 0x01, 0x00], // x = 95000
        &[0xB8, 0x11, 0xFF, 0xFF], // y = -61000
        &[0xE8, 0x03, 0x00, 0x00], // slide = 1000
        &[0x01],                   // fall = 1 (on its back)
        &[0x92, 0x04, 0x00, 0x00], // lies = 1170
    ]);
    let pushed = EntityPushed {
        vid: 42,
        x: 95_000,
        y: -61_000,
        slide: 1_000,
        fall: 1,
        lies: 1_170,
    };
    check_s2c(ServerMessage::EntityPushed(pushed), &wire);
}

#[test]
fn entity_effect() {
    let wire = [
        0x06, // frame length = 6
        0x37, // id = 55
        0x02, // kind = 2 (a level gained)
        0x2A, 0x00, 0x00, 0x00, // vid = 42
    ];
    let effect = EntityEffect { kind: 2, vid: 42 };
    check_s2c(ServerMessage::EntityEffect(effect), &wire);
}

#[test]
fn entity_skills() {
    let wire = [
        0x09, // frame length = 9
        0x38, // id = 56
        0x2A, 0x00, 0x00, 0x00, // vid = 42
        0x02, 0x00, // skills: 2
        0x04, // skill 4
        0x13, // skill 19
    ];
    let skills = EntitySkills {
        vid: 42,
        skills: vec![4, 19],
    };
    check_s2c(ServerMessage::EntitySkills(skills), &wire);
}

#[test]
fn cast() {
    let wire = [
        0x03, // frame length = 3
        0x2A, // id = 42
        0x5A, 0x00, // angle = 90 (east)
    ];
    check_c2s(ClientMessage::Cast(Cast { angle: 90 }), &wire);
}

#[test]
fn reel_in() {
    let wire = [
        0x01, // frame length = 1
        0x2B, // id = 43
    ];
    check_c2s(ClientMessage::ReelIn(ReelIn), &wire);
}

#[test]
fn key_login() {
    let public_key: [u8; 32] = std::array::from_fn(|i| i as u8);
    let signature: [u8; 64] = std::array::from_fn(|i| 0x40 + i as u8);
    let wire = concat(&[
        &[0x61],     // frame length = 97
        &[0x2C],     // id = 44
        &public_key, // public_key: 32 bytes, 0x00 to 0x1F
        &signature,  // signature: 64 bytes, 0x40 to 0x7F
    ]);
    assert_eq!(wire.len(), 98);
    check_c2s(
        ClientMessage::KeyLogin(KeyLogin {
            public_key,
            signature,
        }),
        &wire,
    );
}

#[test]
fn place() {
    let wire = concat(&[
        &[0x1C],                   // frame length = 28
        &[0x2D],                   // id = 45
        &[0x00, 0x00, 0x00, 0x00], // id = 0 (a new placement)
        &[0x00],                   // kind = 0 (a group of one monster)
        &[0x65, 0x00, 0x00, 0x00], // number = 101
        &[0x10, 0x27, 0x00, 0x00], // x = 10000
        &[0x20, 0x4E, 0x00, 0x00], // y = 20000
        &[0x01, 0x5A, 0x00],       // rotation = Some(90)
        &[0x05],                   // count = 5
        &[0xB0, 0x04],             // radius = 1200
        &[0x3C, 0x00, 0x00, 0x00], // respawn = 60
    ]);
    let placement = Placement {
        id: 0,
        kind: 0,
        number: 101,
        x: 10_000,
        y: 20_000,
        rotation: Some(90),
        count: 5,
        radius: 1200,
        respawn: 60,
    };
    check_c2s(ClientMessage::Place(Place { placement }), &wire);
}

#[test]
fn unplace() {
    let wire = [
        0x05, // frame length = 5
        0x2E, // id = 46
        0x07, 0x00, 0x00, 0x00, // id = 7
    ];
    check_c2s(ClientMessage::Unplace(Unplace { id: 7 }), &wire);
}

#[test]
fn lay_item() {
    let wire = concat(&[
        &[0x0E],                   // frame length = 14
        &[0x2F],                   // id = 47
        &[0x79, 0x69, 0x00, 0x00], // vnum = 27001
        &[0x05],                   // count = 5
        &[0x10, 0x27, 0x00, 0x00], // x = 10000
        &[0x9C, 0xFF, 0xFF, 0xFF], // y = -100
    ]);
    let lay = LayItem {
        vnum: 27_001,
        count: 5,
        x: 10_000,
        y: -100,
    };
    check_c2s(ClientMessage::LayItem(lay), &wire);
}

#[test]
fn ask_economy() {
    let wire = [
        0x06, // frame length = 6
        0x30, // id = 48
        0x01, // kind = 1 (a monster's loot)
        0x65, 0x00, 0x00, 0x00, // number = 101
    ];
    let ask = AskEconomy {
        kind: 1,
        number: 101,
    };
    check_c2s(ClientMessage::AskEconomy(ask), &wire);
}

#[test]
fn set_shop() {
    let wire = concat(&[
        &[0x18],                   // frame length = 24
        &[0x31],                   // id = 49
        &[0x29, 0x23, 0x00, 0x00], // npc = 9001
        &[0x01],                   // offers = Some
        &[0x02, 0x00],             //   2 of them
        &[0x79, 0x69, 0x00, 0x00], //   vnum = 27001
        &[0x05],                   //   count = 5
        &[0x01],                   //   price = Some
        &[0x64, 0x00, 0x00, 0x00], //     100
        &[0x0A, 0x00, 0x00, 0x00], //   vnum = 10
        &[0x01],                   //   count = 1
        &[0x00],                   //   price = None
    ]);
    let set = SetShop {
        npc: 9001,
        offers: Some(vec![
            ShopOffer {
                vnum: 27_001,
                count: 5,
                price: Some(100),
            },
            ShopOffer {
                vnum: 10,
                count: 1,
                price: None,
            },
        ]),
    };
    check_c2s(ClientMessage::SetShop(set), &wire);
    let wire = [
        0x06, // frame length = 6
        0x31, // id = 49
        0x29, 0x23, 0x00, 0x00, // npc = 9001
        0x00, // offers = None (the content's again)
    ];
    let set = SetShop {
        npc: 9001,
        offers: None,
    };
    check_c2s(ClientMessage::SetShop(set), &wire);
}

/// A loot of 10 to 20 gold half the time and one item, and its bytes.
fn loot() -> (Loot, Vec<u8>) {
    let wire = concat(&[
        &[0x0A, 0x00, 0x00, 0x00], // gold_least = 10
        &[0x14, 0x00, 0x00, 0x00], // gold_most = 20
        &[0x20, 0xA1, 0x07, 0x00], // gold_chance = 500000
        &[0x01, 0x00],             // drops: 1
        &[0x79, 0x69, 0x00, 0x00], //   vnum = 27001
        &[0x03],                   //   count = 3
        &[0x10, 0x27, 0x00, 0x00], //   chance = 10000
    ]);
    let loot = Loot {
        gold_least: 10,
        gold_most: 20,
        gold_chance: 500_000,
        drops: vec![LootDrop {
            vnum: 27_001,
            count: 3,
            chance: 10_000,
        }],
    };
    (loot, wire)
}

#[test]
fn set_loot() {
    let (loot, bytes) = loot();
    let wire = concat(&[
        &[0x1D],                   // frame length = 29
        &[0x32],                   // id = 50
        &[0x65, 0x00, 0x00, 0x00], // monster = 101
        &[0x01],                   // loot = Some
        &bytes,
    ]);
    let set = SetLoot {
        monster: 101,
        loot: Some(loot),
    };
    check_c2s(ClientMessage::SetLoot(set), &wire);
}

/// A start at level 5 with 1,000 gold and a sword for warriors, and its
/// bytes.
fn start() -> (Start, Vec<u8>) {
    let wire = concat(&[
        &[0x05],                   // level = 5
        &[0xE8, 0x03, 0x00, 0x00], // gold = 1000
        &[0x01, 0x00],             // items: 1
        &[0x0A, 0x00, 0x00, 0x00], //   vnum = 10
        &[0x01],                   //   count = 1
        &[0x11],                   //   races = 0 and 4
        &[0x01],                   //   worn = true
    ]);
    let start = Start {
        level: 5,
        gold: 1_000,
        items: vec![StartItem {
            vnum: 10,
            count: 1,
            races: 0b0001_0001,
            worn: true,
        }],
    };
    (start, wire)
}

#[test]
fn set_start() {
    let (start, bytes) = start();
    let wire = concat(&[
        &[0x10], // frame length = 16
        &[0x33], // id = 51
        &[0x01], // start = Some
        &bytes,
    ]);
    let set = SetStart { start: Some(start) };
    check_c2s(ClientMessage::SetStart(set), &wire);
}

#[test]
fn shop_stock() {
    let wire = concat(&[
        &[0x12],                   // frame length = 18
        &[0x3F],                   // id = 63
        &[0x29, 0x23, 0x00, 0x00], // npc = 9001
        &[0x01],                   // own = true
        &[0x01, 0x00],             // goods: 1
        &[0x02],                   //   position = 2
        &[0x79, 0x69, 0x00, 0x00], //   vnum = 27001
        &[0x64, 0x00, 0x00, 0x00], //   price = 100
        &[0x05],                   //   count = 5
    ]);
    let stock = ShopStock {
        npc: 9001,
        own: true,
        goods: vec![ShopGood {
            position: 2,
            vnum: 27_001,
            price: 100,
            count: 5,
        }],
    };
    check_s2c(ServerMessage::ShopStock(stock), &wire);
}

#[test]
fn monster_loot() {
    let (loot, bytes) = loot();
    let wire = concat(&[
        &[0x1D],                   // frame length = 29
        &[0x40],                   // id = 64
        &[0x65, 0x00, 0x00, 0x00], // monster = 101
        &[0x00],                   // own = false
        &bytes,
    ]);
    let told = MonsterLoot {
        monster: 101,
        own: false,
        loot,
    };
    check_s2c(ServerMessage::MonsterLoot(told), &wire);
}

#[test]
fn character_start() {
    let (start, bytes) = start();
    let wire = concat(&[
        &[0x10], // frame length = 16
        &[0x41], // id = 65
        &[0x01], // own = true
        &bytes,
    ]);
    let told = CharacterStart { own: true, start };
    check_s2c(ServerMessage::CharacterStart(told), &wire);
}

#[test]
fn can_build() {
    let wire = [
        0x03, // frame length = 3
        0x3B, // id = 59
        0xE8, 0x03, // most = 1000
    ];
    check_s2c(ServerMessage::CanBuild(CanBuild { most: 1000 }), &wire);
}

#[test]
fn placed() {
    let wire = concat(&[
        &[0x1A],                   // frame length = 26
        &[0x3C],                   // id = 60
        &[0x03, 0x00, 0x00, 0x00], // id = 3
        &[0x02],                   // kind = 2 (an NPC)
        &[0x51, 0x23, 0x00, 0x00], // number = 9041
        &[0x9C, 0xFF, 0xFF, 0xFF], // x = -100
        &[0xC8, 0x00, 0x00, 0x00], // y = 200
        &[0x00],                   // rotation = None
        &[0x01],                   // count = 1
        &[0x00, 0x00],             // radius = 0
        &[0x00, 0x00, 0x00, 0x00], // respawn = 0
    ]);
    let placement = Placement {
        id: 3,
        kind: 2,
        number: 9041,
        x: -100,
        y: 200,
        rotation: None,
        count: 1,
        radius: 0,
        respawn: 0,
    };
    check_s2c(ServerMessage::Placed(Placed { placement }), &wire);
}

#[test]
fn placeables() {
    let wire = concat(&[
        &[0x16],                   // frame length = 22
        &[0x3E],                   // id = 62
        &[0x01],                   // kind = 1 (packs)
        &[0x02, 0x00],             // entries: 2
        &[0x07, 0x00, 0x00, 0x00], //   number = 7
        &[0x65, 0x00, 0x00, 0x00], //   look = 101
        &[0x03],                   //   count = 3
        &[0x08, 0x00, 0x00, 0x00], //   number = 8
        &[0x66, 0x00, 0x00, 0x00], //   look = 102
        &[0x01],                   //   count = 1
    ]);
    let placeables = Placeables {
        kind: 1,
        entries: vec![
            Placeable {
                number: 7,
                look: 101,
                count: 3,
            },
            Placeable {
                number: 8,
                look: 102,
                count: 1,
            },
        ],
    };
    check_s2c(ServerMessage::Placeables(placeables), &wire);
}

#[test]
fn wearables() {
    let wire = concat(&[
        &[0x0F],                   // frame length = 15
        &[0x42],                   // id = 66
        &[0x02, 0x00],             // entries: 2
        &[0x0A, 0x00, 0x00, 0x00], //   vnum = 10
        &[0x77],                   //   races = 0b0111_0111 (no shaman)
        &[0x05],                   //   level = 5
        &[0x0B, 0x00, 0x00, 0x00], //   vnum = 11
        &[0xFF],                   //   races = 0xFF (everyone)
        &[0x00],                   //   level = 0 (any)
    ]);
    let wearable = |vnum, races, level| Wearable { vnum, races, level };
    let wearables = Wearables {
        entries: vec![wearable(10, 0b0111_0111, 5), wearable(11, 0xFF, 0)],
    };
    check_s2c(ServerMessage::Wearables(wearables), &wire);
}

#[test]
fn unplaced() {
    let wire = [
        0x05, // frame length = 5
        0x3D, // id = 61
        0x03, 0x00, 0x00, 0x00, // id = 3
    ];
    check_s2c(ServerMessage::Unplaced(Unplaced { id: 3 }), &wire);
}

#[test]
fn fishing() {
    let wire = [
        0x0E, // frame length = 14
        0x39, // id = 57
        0x2A, 0x00, 0x00, 0x00, // vid = 42
        0x02, // step = 2 (a bite)
        0x10, 0x27, 0x00, 0x00, // x = 10000
        0xF0, 0xD8, 0xFF, 0xFF, // y = -10000
    ];
    let fishing = Fishing {
        vid: 42,
        step: 2,
        x: 10_000,
        y: -10_000,
    };
    check_s2c(ServerMessage::Fishing(fishing), &wire);
}

#[test]
fn item_boosts() {
    let wire = [
        0x10, // frame length = 16
        0x3A, // id = 58
        0x01, 0x00, // boosts: 1
        0xE6, 0x6C, 0x00, 0x00, // item = 27878
        0x0D, // point = 13 (strength)
        0x0A, 0x00, 0x00, 0x00, // amount = 10
        0x58, 0x02, 0x00, 0x00, // seconds = 600
    ];
    let boosts = ItemBoosts {
        boosts: vec![ItemBoost {
            item: 27_878,
            point: 13,
            amount: 10,
            seconds: 600,
        }],
    };
    check_s2c(ServerMessage::ItemBoosts(boosts), &wire);
}

#[test]
fn affects() {
    let wire = [
        0x17, // frame length = 23
        0x34, // id = 52
        0x02, 0x00, // affects: 2
        0x03, // skill 3
        0x01, // point 1 (attack speed)
        0x19, 0x00, 0x00, 0x00, // amount = 25
        0x5A, 0x00, 0x00, 0x00, // seconds = 90
        0x13, // skill 19
        0x02, // point 2 (movement speed)
        0xF6, 0xFF, 0xFF, 0xFF, // amount = -10
        0x78, 0x00, 0x00, 0x00, // seconds = 120
    ];
    let affects = Affects {
        affects: vec![
            Affect {
                skill: 3,
                point: 1,
                amount: 25,
                seconds: 90,
            },
            Affect {
                skill: 19,
                point: 2,
                amount: -10,
                seconds: 120,
            },
        ],
    };
    check_s2c(ServerMessage::Affects(affects), &wire);
    let wire = [0x03, 0x34, 0x00, 0x00]; // the last one ended
    check_s2c(ServerMessage::Affects(Affects { affects: vec![] }), &wire);
}

#[test]
fn a_heal_is_damage_with_flag_64() {
    let wire = [
        0x0A, // frame length = 10
        0x16, // id = 22
        0x07, 0x00, 0x00, 0x00, // vid = 7
        0x40, // flags = 64 (a heal)
        0x2C, 0x01, 0x00, 0x00, // amount = 300, given
    ];
    let heal = Damage {
        vid: 7,
        flags: 64,
        amount: 300,
    };
    check_s2c(ServerMessage::Damage(heal), &wire);
}

// ---------------------------------------------------------------------------
// Tables, refusals and frames

#[test]
fn ids_skip_only_the_retired_ones_and_the_hello_never_moves() {
    let ids = |table: &[m2_protocol::MessageSpec]| table.iter().map(|m| m.id).collect::<Vec<_>>();
    // c2s 3 and s2c 5 are reserved: no message has them.
    assert_eq!(
        ids(CLIENT_MESSAGES),
        (1..=86).filter(|id| *id != 3).collect::<Vec<_>>()
    );
    assert_eq!(
        ids(SERVER_MESSAGES),
        (1..=104).filter(|id| *id != 5).collect::<Vec<_>>()
    );
    assert_eq!(
        ClientMessage::decode(&[0x03, 0x00, 0x00, 0x00, 0x00]),
        Err(DecodeError::UnknownId { id: 3 })
    );
    // These three must keep their ids in every version.
    assert_eq!(Hello::ID, 1);
    assert_eq!(Welcome::ID, 1);
    assert_eq!(Refused::ID, 2);
    assert_eq!(
        spec_of(CLIENT_MESSAGES, 4).map(|m| m.secrets),
        Some(&["ticket"][..])
    );
    assert_eq!(
        spec_of(CLIENT_MESSAGES, 28).map(|m| m.secrets),
        Some(&["code", "verifier"][..])
    );
    assert_eq!(
        spec_of(SERVER_MESSAGES, 37).map(|m| m.secrets),
        Some(&["ticket"][..])
    );
}

#[test]
fn secrets_never_show_and_are_blanked() {
    let login = ClientMessage::TicketLogin(TicketLogin {
        username: "admin".into(),
        ticket: vec![0xBE; 32],
    });
    let shown = format!("{login:?}");
    assert!(
        shown.contains("admin") && shown.contains("<redacted>"),
        "{shown}"
    );
    assert!(!shown.contains("190"), "{shown}");
    let ClientMessage::TicketLogin(blank) = login.redacted() else {
        panic!("redacted() keeps the message");
    };
    assert_eq!(
        (blank.username.as_str(), blank.ticket.as_slice()),
        ("admin", &[][..])
    );
    let provider = ClientMessage::ProviderLogin(ProviderLogin {
        provider: "google".into(),
        code: "the-code".into(),
        verifier: "the-verifier".into(),
        redirect: "http://127.0.0.1:52817/callback".into(),
    });
    let shown = format!("{provider:?}");
    assert!(
        shown.contains("google") && shown.contains("52817"),
        "{shown}"
    );
    assert!(
        !shown.contains("the-code") && !shown.contains("the-verifier"),
        "{shown}"
    );
    let ClientMessage::ProviderLogin(blank) = provider.redacted() else {
        panic!("redacted() keeps the message");
    };
    assert_eq!((blank.code.as_str(), blank.verifier.as_str()), ("", ""));
    assert_eq!(blank.provider, "google");
    let signed_in = ServerMessage::SignedIn(SignedIn {
        account: "google:2fh4kq7m3xw9a".into(),
        ticket: vec![0xBE; 32],
    });
    assert!(!format!("{signed_in:?}").contains("190"));
    assert_eq!(
        signed_in.redacted(),
        ServerMessage::SignedIn(SignedIn {
            account: "google:2fh4kq7m3xw9a".into(),
            ticket: vec![],
        })
    );
    // Messages without secrets come back the same.
    let pong = ClientMessage::Pong(Pong);
    assert_eq!(pong.redacted(), pong);
}

#[test]
fn bad_messages_are_errors() {
    // An id nobody sends.
    assert_eq!(
        ServerMessage::decode(&[0x7F]),
        Err(DecodeError::UnknownId { id: 127 })
    );
    assert_eq!(
        ClientMessage::decode(&[0x80, 0x01]),
        Err(DecodeError::UnknownId { id: 128 })
    );
    // Another message's bytes.
    assert_eq!(
        TicketLogin::from_bytes(&[0x02]),
        Err(DecodeError::WrongId {
            expected: 4,
            found: 2
        })
    );
    // A name longer than its field: 65 bytes for string<64>.
    let mut long = vec![0x0B, 0x10, 0, 0, 0, 0x00, 0x41, 0x00];
    long.extend([b'a'; 65]);
    assert!(matches!(
        ServerMessage::decode(&long),
        Err(DecodeError::TooLong {
            len: 65,
            max: 64,
            ..
        })
    ));
    // Not UTF-8.
    assert!(matches!(
        ClientMessage::decode(&[0x08, 0x00, 0x01, 0x00, 0xFF]),
        Err(DecodeError::BadUtf8 { .. })
    ));
    // Five characters for a list of at most four.
    assert!(matches!(
        ServerMessage::decode(&[0x08, 0x05, 0x00]),
        Err(DecodeError::TooMany {
            count: 5,
            max: 4,
            ..
        })
    ));
    // An option's tag and a boolean that are not 0 or 1.
    assert_eq!(
        ClientMessage::decode(&[0x18, 0x01, 0x02]),
        Err(DecodeError::BadTag { at: 2, value: 2 })
    );
    assert_eq!(
        ClientMessage::decode(&[0x1A, 0x02]),
        Err(DecodeError::BadTag { at: 1, value: 2 })
    );
    // Cut short, and too long.
    assert!(matches!(
        ServerMessage::decode(&[0x16, 0x20, 0x00]),
        Err(DecodeError::UnexpectedEnd { .. })
    ));
    assert_eq!(
        ServerMessage::decode(&[0x03, 0x00]),
        Err(DecodeError::TrailingBytes { count: 1 })
    );
    // An id in more bytes than it needs.
    assert_eq!(
        ServerMessage::decode(&[0x83, 0x00]),
        Err(DecodeError::BadVarint { at: 0 })
    );
    // A string too long to send.
    let chat = ClientMessage::SendChat(SendChat {
        kind: 0,
        text: "a".repeat(513),
    });
    assert_eq!(
        chat.to_bytes(),
        Err(EncodeError::TooLong { len: 513, max: 512 })
    );
}

#[test]
fn frames_split_join_and_refuse() {
    let chat = ServerMessage::Chat(Chat {
        kind: 0,
        vid: 0,
        empire: 0,
        text: "x".repeat(200),
    });
    let long = frame(&chat.to_bytes().unwrap(), MAX).unwrap();
    // 209 bytes of message (id, kind, vid, empire, length, text): a
    // two-byte length.
    assert_eq!(&long[..3], &[0xD1, 0x01, 0x0E]);
    let ping = frame(&ServerMessage::Ping(Ping).to_bytes().unwrap(), MAX).unwrap();
    let stream = [ping.as_slice(), &long, &ping].concat();
    for cut in 1..stream.len() {
        let mut deframer = Deframer::new(MAX);
        let mut got = Vec::new();
        for part in [&stream[..cut], &stream[cut..]] {
            deframer.push(part);
            while let Some(message) = deframer.next_frame().unwrap() {
                got.push(ServerMessage::decode(&message).unwrap());
            }
        }
        assert_eq!(
            got,
            [
                ServerMessage::Ping(Ping),
                chat.clone(),
                ServerMessage::Ping(Ping)
            ],
            "cut at {cut}"
        );
        assert_eq!(deframer.buffered(), 0);
    }

    // Too large: refused from its length alone, and for good.
    let mut deframer = Deframer::new(100);
    deframer.push(&[0xD0, 0x01]);
    let error = WireError::TooLarge {
        offset: 0,
        len: 208,
        max: 100,
    };
    assert_eq!(deframer.next_frame(), Err(error.clone()));
    deframer.push(&[0x01, 0x03]);
    assert_eq!(deframer.next_frame(), Err(error));
    // Empty, and a length in too many bytes.
    let mut deframer = Deframer::new(MAX);
    deframer.push(&[0x01, 0x03, 0x00]);
    assert_eq!(deframer.next_frame(), Ok(Some(vec![0x03])));
    assert_eq!(deframer.next_frame(), Err(WireError::Empty { offset: 2 }));
    let mut deframer = Deframer::new(MAX);
    deframer.push(&[0x81, 0x00]);
    assert_eq!(
        deframer.next_frame(),
        Err(WireError::BadLength { offset: 0 })
    );
    // A length cut short waits for its next byte.
    let mut deframer = Deframer::new(MAX);
    deframer.push(&[0x81]);
    assert_eq!(deframer.next_frame(), Ok(None));
    // Too large to send.
    assert_eq!(
        frame(&[0; 101], 100),
        Err(WireError::MessageTooLarge { len: 101, max: 100 })
    );
}

#[test]
fn trade_requests() {
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x3C],                   // id = 60
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
    ]);
    let ask = AskToTrade { vid: 10_000 };
    check_c2s(ClientMessage::AskToTrade(ask), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x3D],       // id = 61
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x01], // accept = true
    ]);
    let answer = AnswerTrade {
        name: "Ann".into(),
        accept: true,
    };
    check_c2s(ClientMessage::AnswerTrade(answer), &wire);
}

#[test]
fn what_we_put_into_a_trade() {
    let wire = concat(&[
        &[0x05],       // frame length = 5
        &[0x3E],       // id = 62
        &[0x2D, 0x00], // slot = 45
        &[0x14],       // count = 20
        &[0x05],       // place = 5
    ]);
    let offer = OfferItem {
        slot: 45,
        count: 20,
        place: 5,
    };
    check_c2s(ClientMessage::OfferItem(offer), &wire);
    let wire = concat(&[
        &[0x02], // frame length = 2
        &[0x3F], // id = 63
        &[0x05], // place = 5
    ]);
    let back = TakeBackItem { place: 5 };
    check_c2s(ClientMessage::TakeBackItem(back), &wire);
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x40],                   // id = 64
        &[0x40, 0x42, 0x0F, 0x00], // gold = 1000000
    ]);
    let gold = OfferGold { gold: 1_000_000 };
    check_c2s(ClientMessage::OfferGold(gold), &wire);
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x41],                   // id = 65
        &[0x07, 0x00, 0x00, 0x00], // turn = 7
    ]);
    let accept = AcceptTrade { turn: 7 };
    check_c2s(ClientMessage::AcceptTrade(accept), &wire);
    let wire = concat(&[
        &[0x01], // frame length = 1
        &[0x42], // id = 66
    ]);
    check_c2s(ClientMessage::CloseTrade(CloseTrade), &wire);
}

#[test]
fn a_trade_as_the_server_tells_it() {
    let wire = concat(&[
        &[0x06],       // frame length = 6
        &[0x4F],       // id = 79
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
    ]);
    let asked = TradeAsked { name: "Ann".into() };
    check_s2c(ServerMessage::TradeAsked(asked), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x50],       // id = 80
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x04], // notice = 4 (they are trading already)
    ]);
    let notice = TradeNotice {
        name: "Bob".into(),
        notice: 4,
    };
    check_s2c(ServerMessage::TradeNotice(notice), &wire);
    let wire = concat(&[
        &[0x32],                   // frame length = 50
        &[0x51],                   // id = 81
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
        &[0x03, 0x00],             // name: 3 bytes
        b"Bob",
        &[0x07, 0x00, 0x00, 0x00], // turn = 7
        // Ours:
        &[0xF4, 0x01, 0x00, 0x00], // gold = 500
        &[0x01],                   // accepted = true
        &[0x01, 0x00],             // 1 item
        &[0x05],                   // place = 5
        &[0x2D, 0x00],             // slot = 45
        &[0x13, 0x00, 0x00, 0x00], // vnum = 19
        &[0x01],                   // count = 1
        &[0x01, 0x00, 0x00, 0x00], // socket 1: free
        &[0x44, 0x6D, 0x00, 0x00], // socket 2: item 27972
        &[0x00, 0x00, 0x00, 0x00], // socket 3: none
        &[0x00, 0x00],             // no bonuses
        // Theirs:
        &[0x00, 0x00, 0x00, 0x00], // gold = 0
        &[0x00],                   // accepted = false
        &[0x00, 0x00],             // no items
    ]);
    let trade = Trade {
        vid: 10_000,
        name: "Bob".into(),
        turn: 7,
        ours: TradeSide {
            gold: 500,
            accepted: true,
            items: vec![TradeItem {
                place: 5,
                slot: 45,
                vnum: 19,
                count: 1,
                sockets: [1, 27_972, 0],
                bonuses: Vec::new(),
            }],
        },
        theirs: TradeSide {
            gold: 0,
            accepted: false,
            items: Vec::new(),
        },
    };
    check_s2c(ServerMessage::Trade(trade), &wire);
    let wire = concat(&[
        &[0x02], // frame length = 2
        &[0x52], // id = 82
        &[0x03], // reason = 3 (too far apart)
    ]);
    let ended = TradeEnded { reason: 3 };
    check_s2c(ServerMessage::TradeEnded(ended), &wire);
}

#[test]
fn party_requests() {
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x35],                   // id = 53
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
    ]);
    let invite = InviteToParty { vid: 10_000 };
    check_c2s(ClientMessage::InviteToParty(invite), &wire);
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x36],                   // id = 54
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
    ]);
    let ask = AskToJoinParty { vid: 10_000 };
    check_c2s(ClientMessage::AskToJoinParty(ask), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x37],       // id = 55
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x01], // accept = true
    ]);
    let answer = AnswerParty {
        name: "Ann".into(),
        accept: true,
    };
    check_c2s(ClientMessage::AnswerParty(answer), &wire);
}

#[test]
fn party_orders() {
    let wire = concat(&[
        &[0x01], // frame length = 1
        &[0x38], // id = 56
    ]);
    check_c2s(ClientMessage::LeaveParty(LeaveParty), &wire);
    let wire = concat(&[
        &[0x03],       // frame length = 3
        &[0x39],       // id = 57
        &[0x02, 0x01], // member = 258
    ]);
    let remove = RemoveFromParty { member: 258 };
    check_c2s(ClientMessage::RemoveFromParty(remove), &wire);
    let wire = concat(&[
        &[0x04],       // frame length = 4
        &[0x3A],       // id = 58
        &[0x02, 0x00], // member = 2
        &[0x06],       // role = 6 (berserker)
    ]);
    let role = SetPartyRole { member: 2, role: 6 };
    check_c2s(ClientMessage::SetPartyRole(role), &wire);
    let wire = concat(&[
        &[0x02], // frame length = 2
        &[0x3B], // id = 59
        &[0x01], // share = 1 (evenly)
    ]);
    let share = SetPartyShare { share: 1 };
    check_c2s(ClientMessage::SetPartyShare(share), &wire);
}

#[test]
fn party_asked_and_notice() {
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x46],       // id = 70
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x00], // join = false: it invites us
    ]);
    let asked = PartyAsked {
        name: "Ann".into(),
        join: false,
    };
    check_s2c(ServerMessage::PartyAsked(asked), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x47],       // id = 71
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x0B], // notice = 11 (declined)
    ]);
    let notice = PartyNotice {
        name: "Bob".into(),
        notice: 11,
    };
    check_s2c(ServerMessage::PartyNotice(notice), &wire);
}

/// A member of a party, and its bytes.
fn party_member() -> (PartyMember, Vec<u8>) {
    let bytes = concat(&[
        &[0x02, 0x00], // member = 2
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
        &[0x1E],                   // level = 30
        &[0x4B],                   // health = 75
        &[0x02],                   // role = 2 (attacker)
        &[0x19, 0x00],             // bonus = 25
        &[0x0C],                   // experience = 12
    ]);
    let member = PartyMember {
        member: 2,
        name: "Bob".into(),
        vid: 10_000,
        level: 30,
        health: 75,
        role: 2,
        bonus: 25,
        experience: 12,
    };
    (member, bytes)
}

#[test]
fn party_and_its_members() {
    let (member, bytes) = party_member();
    let wire = concat(&[
        &[0x17],       // frame length = 23
        &[0x48],       // id = 72
        &[0x02, 0x00], // you = 2
        &[0x01],       // share = 1 (evenly)
        &[0x01, 0x00], // members: 1
        &bytes,
    ]);
    let party = Party {
        you: 2,
        share: 1,
        members: vec![member.clone()],
    };
    check_s2c(ServerMessage::Party(party), &wire);
    let wire = concat(&[
        &[0x12], // frame length = 18
        &[0x49], // id = 73
        &bytes,
    ]);
    let changed = PartyMemberChanged { member };
    check_s2c(ServerMessage::PartyMemberChanged(changed), &wire);
}

#[test]
fn party_changes() {
    let wire = concat(&[
        &[0x04],       // frame length = 4
        &[0x4A],       // id = 74
        &[0x02, 0x00], // member = 2
        &[0x32],       // health = 50
    ]);
    let health = PartyMemberHealth {
        member: 2,
        health: 50,
    };
    check_s2c(ServerMessage::PartyMemberHealth(health), &wire);
    let wire = concat(&[
        &[0x03],       // frame length = 3
        &[0x4B],       // id = 75
        &[0x02, 0x00], // member = 2
    ]);
    let left = PartyMemberLeft { member: 2 };
    check_s2c(ServerMessage::PartyMemberLeft(left), &wire);
    let wire = concat(&[
        &[0x02], // frame length = 2
        &[0x4C], // id = 76
        &[0x02], // reason = 2 (sent away)
    ]);
    let ended = PartyEnded { reason: 2 };
    check_s2c(ServerMessage::PartyEnded(ended), &wire);
    let wire = concat(&[
        &[0x02], // frame length = 2
        &[0x4D], // id = 77
        &[0x01], // share = 1 (evenly)
    ]);
    let share = PartyShare { share: 1 };
    check_s2c(ServerMessage::PartyShare(share), &wire);
    let wire = concat(&[
        &[0x05],       // frame length = 5
        &[0x4E],       // id = 78
        &[0x02, 0x00], // roles: 2
        &[0x02, 0x06], // attacker, berserker
    ]);
    let roles = PartyRoles { roles: vec![2, 6] };
    check_s2c(ServerMessage::PartyRoles(roles), &wire);
}

#[test]
fn the_biggest_messages_fit_their_frame_limits() {
    // Every field at its maximum.
    let chat = ClientMessage::SendChat(SendChat {
        kind: 0,
        text: "a".repeat(512),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(chat.len(), 516);
    let provider = ClientMessage::ProviderLogin(ProviderLogin {
        provider: "a".repeat(16),
        code: "a".repeat(4096),
        verifier: "a".repeat(128),
        redirect: "a".repeat(64),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(provider.len(), 4_313);
    let whisper = ClientMessage::SendWhisper(SendWhisper {
        name: "a".repeat(24),
        text: "a".repeat(512),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(whisper.len(), 541);
    assert!(chat.len() < provider.len());
    assert!(whisper.len() < provider.len());
    assert!(frame(&provider, MAX_CLIENT_FRAME).is_ok());

    let skill = |skill| SkillState {
        skill,
        level: 40,
        grade: 3,
        next_read: u32::MAX,
    };
    let skills = ServerMessage::Skills(Skills {
        skills: (0..=254).map(skill).collect(),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(skills.len(), 1_788);
    let points = ServerMessage::Points(Points {
        points: (0..=254)
            .map(|point| PointValue {
                point,
                value: u32::MAX,
            })
            .collect(),
    })
    .to_bytes()
    .unwrap();
    let chat = ServerMessage::Chat(Chat {
        kind: 0,
        vid: 0,
        empire: 0,
        text: "a".repeat(1024),
    })
    .to_bytes()
    .unwrap();
    let list = ServerMessage::CharacterList(CharacterList {
        characters: (0..4)
            .map(|slot| Character {
                slot,
                name: "a".repeat(64),
                guild: "a".repeat(64),
                ..hero()
            })
            .collect(),
    })
    .to_bytes()
    .unwrap();
    // Names are 1 to 24 ASCII letters and digits (the character list's
    // rules), so a full friends list stays under Skills.
    let friends = ServerMessage::Friends(Friends {
        friends: (0..64)
            .map(|_| Friend {
                name: "a".repeat(24),
                online: true,
            })
            .collect(),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(friends.len(), 1_731);
    let whisper = ServerMessage::Whisper(Whisper {
        name: "a".repeat(24),
        mine: false,
        text: "a".repeat(512),
    })
    .to_bytes()
    .unwrap();
    // A trade with every place of both sides taken.
    let side = TradeSide {
        gold: u32::MAX,
        accepted: true,
        items: (0..12)
            .map(|place| TradeItem {
                place,
                slot: 89,
                vnum: u32::MAX,
                count: u8::MAX,
                sockets: [u32::MAX; 3],
                bonuses: vec![ItemBonus { kind: 1, value: 1 }; 7],
            })
            .collect(),
    };
    let trade = ServerMessage::Trade(Trade {
        vid: u32::MAX,
        name: "a".repeat(24),
        turn: u32::MAX,
        ours: side.clone(),
        theirs: side,
    })
    .to_bytes()
    .unwrap();
    assert_eq!(trade.len(), 1_081);
    for other in [&points, &chat, &list, &friends, &whisper, &trade] {
        assert!(other.len() < skills.len());
    }
    assert!(frame(&skills, MAX_SERVER_FRAME).is_ok());
    // A full Placeables is bigger than all of them, and still fits.
    let placeables = ServerMessage::Placeables(Placeables {
        kind: 0,
        entries: (0..400)
            .map(|number| Placeable {
                number,
                look: u32::MAX,
                count: u8::MAX,
            })
            .collect(),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(placeables.len(), 3_604);
    assert!(frame(&placeables, MAX_SERVER_FRAME).is_ok());
    // But for the largest guild, which does too; its board and its mark are
    // smaller.
    let guild = ServerMessage::Guild(Guild {
        guild: u32::MAX,
        you: u16::MAX,
        most: u8::MAX,
        ranks: (0..15)
            .map(|_| GuildRank {
                name: "a".repeat(24),
                rights: 7,
            })
            .collect(),
        members: (0..100)
            .map(|member| GuildMember {
                member,
                name: "a".repeat(24),
                class: 7,
                level: u8::MAX,
                rank: 15,
                online: true,
            })
            .collect(),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(guild.len(), 3_617);
    assert!(frame(&guild, MAX_SERVER_FRAME).is_ok());
    let board = ServerMessage::GuildBoard(GuildBoard {
        posts: (0..12)
            .map(|post| GuildPost {
                post,
                writer: "a".repeat(24),
                text: "a".repeat(200),
                announcement: true,
            })
            .collect(),
    })
    .to_bytes()
    .unwrap();
    assert_eq!(board.len(), 2_799);
    let mark = ClientMessage::SetGuildMark(SetGuildMark {
        mark: vec![u8::MAX; 768],
    });
    assert_eq!(mark.to_bytes().unwrap().len(), 771);
}

// ---------------------------------------------------------------------------
// Properties

/// Strings of at most `max` bytes of UTF-8, any characters.
fn text(max: usize) -> impl Strategy<Value = String> {
    proptest::collection::vec(any::<char>(), 0..max).prop_map(move |chars| {
        let mut text = String::new();
        for c in chars {
            if text.len() + c.len_utf8() > max {
                break;
            }
            text.push(c);
        }
        text
    })
}

fn character() -> impl Strategy<Value = Character> {
    (
        (
            any::<u8>(),
            any::<u32>(),
            text(64),
            any::<u8>(),
            any::<u8>(),
        ),
        (any::<u32>(), any::<[u8; 4]>(), any::<u16>(), any::<u16>()),
        text(64),
    )
        .prop_map(
            |((slot, id, name, class, level), (playtime, stats, body_part, hair_part), guild)| {
                Character {
                    slot,
                    id,
                    name,
                    class,
                    level,
                    playtime,
                    st: stats[0],
                    ht: stats[1],
                    dx: stats[2],
                    iq: stats[3],
                    body_part,
                    hair_part,
                    guild,
                }
            },
        )
}

/// The messages about players' shops.
fn stall_message() -> impl Strategy<Value = ServerMessage> {
    let good = (
        any::<(u8, u32, u8, u32, [u32; 3])>(),
        proptest::collection::vec(any::<(u8, u16)>(), 0..=7),
    );
    let good = good.prop_map(
        |((place, vnum, count, price, sockets), bonuses)| StallGood {
            place,
            vnum,
            count,
            price,
            sockets,
            bonuses: bonuses
                .into_iter()
                .map(|(kind, value)| ItemBonus { kind, value })
                .collect(),
        },
    );
    prop_oneof![
        any::<u16>().prop_map(|slot| ServerMessage::StallSetUp(StallSetUp { slot })),
        (any::<u32>(), any::<u16>(), text(25)).prop_map(|(vid, look, name)| {
            ServerMessage::EntityStall(EntityStall { vid, look, name })
        }),
        (
            any::<u32>(),
            any::<u32>(),
            proptest::collection::vec(good, 0..=40)
        )
            .prop_map(
                |(stall, vid, goods)| ServerMessage::StallOpened(StallOpened { stall, vid, goods })
            ),
        any::<(u32, u8)>()
            .prop_map(|(stall, place)| ServerMessage::StallSold(StallSold { stall, place })),
        any::<u32>().prop_map(|stall| ServerMessage::StallClosed(StallClosed { stall })),
        (any::<(u32, u8, u8)>(), text(24)).prop_map(|((vid, stage, why), name)| {
            ServerMessage::Duel(Duel {
                vid,
                name,
                stage,
                why,
            })
        }),
    ]
}

fn server_message() -> impl Strategy<Value = ServerMessage> {
    prop_oneof![
        prop_oneof![
            any::<(u32, u8, u32, i32, i32, u32)>().prop_map(|(vid, emote, other, x, y, walk)| {
                ServerMessage::EntityEmote(EntityEmote {
                    vid,
                    emote,
                    other,
                    x,
                    y,
                    walk,
                })
            }),
            (text(24), any::<u8>())
                .prop_map(|(name, emote)| ServerMessage::EmoteAsked(EmoteAsked { name, emote })),
            any::<(u32, u8, u8)>().prop_map(|(vid, pages, takes)| {
                ServerMessage::StoreroomOpened(StoreroomOpened { vid, pages, takes })
            }),
            Just(ServerMessage::StoreroomClosed(StoreroomClosed)),
            stall_message(),
            (text(24), any::<u8>()).prop_map(|(name, notice)| ServerMessage::EmoteNotice(
                EmoteNotice { name, notice }
            )),
        ],
        (any::<u8>(), any::<u32>(), any::<u8>(), text(1024)).prop_map(
            |(kind, vid, empire, text)| ServerMessage::Chat(Chat {
                kind,
                vid,
                empire,
                text,
            })
        ),
        proptest::collection::vec(character(), 0..=4)
            .prop_map(|characters| { ServerMessage::CharacterList(CharacterList { characters }) }),
        proptest::collection::vec((any::<u8>(), any::<u32>()), 0..=255).prop_map(|points| {
            let points = points
                .into_iter()
                .map(|(point, value)| PointValue { point, value })
                .collect();
            ServerMessage::PointsChanged(PointsChanged { points })
        }),
        (
            any::<(u8, u16, u32, u8, u32, u32)>(),
            any::<[u32; 3]>(),
            proptest::collection::vec(any::<(u8, u16)>(), 0..=7)
        )
            .prop_map(
                |((window, slot, vnum, count, flags, anti_flags), sockets, bonuses)| {
                    ServerMessage::ItemSet(ItemSet {
                        window,
                        slot,
                        vnum,
                        count,
                        flags,
                        anti_flags,
                        sockets,
                        bonuses: bonuses
                            .into_iter()
                            .map(|(kind, value)| ItemBonus { kind, value })
                            .collect(),
                    })
                }
            ),
        (
            any::<u32>(),
            proptest::collection::vec(any::<(u8, u32, u32, u8)>(), 0..=40)
        )
            .prop_map(|(vid, goods)| ServerMessage::ShopOpened(ShopOpened {
                vid,
                goods: goods
                    .into_iter()
                    .map(|(position, vnum, price, count)| ShopGood {
                        position,
                        vnum,
                        price,
                        count,
                    })
                    .collect(),
            })),
        proptest::collection::vec(any::<(u8, u8, u8, u32)>(), 0..=255).prop_map(|skills| {
            ServerMessage::Skills(Skills {
                skills: skills
                    .into_iter()
                    .map(|(skill, level, grade, next_read)| SkillState {
                        skill,
                        level,
                        grade,
                        next_read,
                    })
                    .collect(),
            })
        }),
        (any::<u8>(), any::<u16>(), any::<u16>(), text(256)).prop_map(
            |(reason, oldest, newest, text)| ServerMessage::Refused(Refused {
                reason,
                oldest,
                newest,
                text,
            })
        ),
        (
            proptest::collection::vec((text(16), text(64), text(512), text(256)), 0..=8),
            text(64),
            any::<bool>()
        )
            .prop_map(
                |(providers, nonce, key_sign_in)| ServerMessage::SignInOptions(SignInOptions {
                    providers: providers
                        .into_iter()
                        .map(|(id, name, authorize, client_id)| Provider {
                            id,
                            name,
                            authorize,
                            client_id,
                        })
                        .collect(),
                    nonce,
                    key_sign_in,
                })
            ),
        (text(64), proptest::collection::vec(any::<u8>(), 0..=32))
            .prop_map(|(account, ticket)| ServerMessage::SignedIn(SignedIn { account, ticket })),
        (any::<u32>(), any::<u32>(), any::<i32>(), any::<i32>()).prop_map(
            |(shooter, target, x, y)| ServerMessage::Projectile(Projectile {
                shooter,
                target,
                x,
                y,
            })
        ),
        (
            (any::<u32>(), any::<i32>(), any::<i32>()),
            (any::<u32>(), any::<u8>(), any::<u32>())
        )
            .prop_map(|((vid, x, y), (slide, fall, lies))| {
                ServerMessage::EntityPushed(EntityPushed {
                    vid,
                    x,
                    y,
                    slide,
                    fall,
                    lies,
                })
            }),
        any::<(u8, u16, u32, u16, u32, [u32; 3], u8)>().prop_map(
            |(work, slot, used, onto, vnum, sockets, chance)| {
                ServerMessage::SocketOffer(SocketOffer {
                    work,
                    slot,
                    used,
                    onto,
                    vnum,
                    sockets,
                    chance,
                })
            }
        ),
        any::<(u8, u16, u32, u16, u32, u8, u8)>().prop_map(
            |(work, slot, used, onto, vnum, chance, last)| {
                ServerMessage::BonusOffer(BonusOffer {
                    work,
                    slot,
                    used,
                    onto,
                    vnum,
                    chance,
                    last,
                })
            }
        ),
        (any::<u16>(), any::<bool>()).prop_map(|(slot, worked)| ServerMessage::UpgradeResult(
            UpgradeResult { slot, worked }
        )),
        (any::<u32>(), any::<u8>(), any::<u8>(), any::<u8>()).prop_map(
            |(vid, job, group, level)| ServerMessage::TeacherOpened(TeacherOpened {
                vid,
                job,
                group,
                level,
            })
        ),
        (any::<u16>(), proptest::collection::vec(any::<u8>(), 0..=12))
            .prop_map(|(slot, skills)| ServerMessage::ChooseSkill(ChooseSkill { slot, skills })),
        (text(24), any::<bool>(), text(512))
            .prop_map(|(name, mine, text)| ServerMessage::Whisper(Whisper { name, mine, text })),
        (text(24), any::<u8>()).prop_map(|(name, reason)| ServerMessage::WhisperRefused(
            WhisperRefused { name, reason }
        )),
        proptest::collection::vec((text(24), any::<bool>()), 0..=64).prop_map(|friends| {
            let friends = friends
                .into_iter()
                .map(|(name, online)| Friend { name, online })
                .collect();
            ServerMessage::Friends(Friends { friends })
        }),
        (text(24), any::<u8>()).prop_map(|(name, status)| ServerMessage::FriendChanged(
            FriendChanged { name, status }
        )),
        party_message(),
        guild_message(),
        text(24).prop_map(|name| ServerMessage::FriendAsked(FriendAsked { name })),
        (text(24), any::<u8>())
            .prop_map(|(name, notice)| ServerMessage::FriendNotice(FriendNotice { name, notice })),
        (any::<u32>(), any::<u16>())
            .prop_map(|(vid, look)| ServerMessage::EntityMount(EntityMount { vid, look })),
        (
            (any::<u8>(), any::<u8>(), any::<u16>()),
            (any::<u16>(), any::<u16>(), any::<u16>()),
            (
                any::<bool>(),
                any::<bool>(),
                any::<u8>(),
                any::<Option<u32>>()
            ),
        )
            .prop_map(
                |(
                    (level, grade, look),
                    (stamina, most, ride_from),
                    (fights, skills, skill_points, summoned),
                )| {
                    ServerMessage::MountState(MountState {
                        level,
                        grade,
                        look,
                        stamina,
                        most,
                        ride_from,
                        fights,
                        skills,
                        skill_points,
                        summoned,
                    })
                }
            ),
        any::<u32>().prop_map(|run_speed| ServerMessage::RunSpeed(RunSpeed { run_speed })),
        (any::<u32>(), proptest::option::of(mount_offer()))
            .prop_map(|(vid, next)| { ServerMessage::StableOpened(StableOpened { vid, next }) }),
        proptest::collection::vec(
            (any::<u8>(), any::<u8>(), any::<i32>(), any::<u32>()).prop_map(
                |(skill, point, amount, seconds)| Affect {
                    skill,
                    point,
                    amount,
                    seconds,
                }
            ),
            0..=64
        )
        .prop_map(|affects| ServerMessage::Affects(Affects { affects })),
        upgrade_offer_message(),
        (any::<u8>(), any::<u32>(), any::<u32>())
            .prop_map(|(kind, from, to)| ServerMessage::Flight(Flight { kind, from, to })),
        (any::<u8>(), any::<u32>())
            .prop_map(|(kind, vid)| ServerMessage::EntityEffect(EntityEffect { kind, vid })),
        (any::<u32>(), proptest::collection::vec(any::<u8>(), 0..=16))
            .prop_map(|(vid, skills)| ServerMessage::EntitySkills(EntitySkills { vid, skills })),
        (any::<u32>(), any::<u8>(), any::<i32>(), any::<i32>())
            .prop_map(|(vid, step, x, y)| { ServerMessage::Fishing(Fishing { vid, step, x, y }) }),
        proptest::collection::vec(
            (any::<u32>(), any::<u8>(), any::<i32>(), any::<u32>()).prop_map(
                |(item, point, amount, seconds)| ItemBoost {
                    item,
                    point,
                    amount,
                    seconds,
                }
            ),
            0..=16
        )
        .prop_map(|boosts| ServerMessage::ItemBoosts(ItemBoosts { boosts })),
        any::<u16>().prop_map(|most| ServerMessage::CanBuild(CanBuild { most })),
        placement().prop_map(|placement| ServerMessage::Placed(Placed { placement })),
        any::<u32>().prop_map(|id| ServerMessage::Unplaced(Unplaced { id })),
        (
            any::<(u32, bool)>(),
            proptest::collection::vec(
                any::<(u8, u32, u32, u8)>().prop_map(|(position, vnum, price, count)| ShopGood {
                    position,
                    vnum,
                    price,
                    count
                }),
                0..=40
            )
        )
            .prop_map(|((npc, own), goods)| {
                ServerMessage::ShopStock(ShopStock { npc, own, goods })
            }),
        (any::<(u32, bool)>(), any_loot()).prop_map(|((monster, own), loot)| {
            ServerMessage::MonsterLoot(MonsterLoot { monster, own, loot })
        }),
        (any::<bool>(), any_start()).prop_map(|(own, start)| {
            ServerMessage::CharacterStart(CharacterStart { own, start })
        }),
        (
            any::<u8>(),
            proptest::collection::vec(
                any::<(u32, u32, u8)>().prop_map(|(number, look, count)| Placeable {
                    number,
                    look,
                    count
                }),
                0..=400
            )
        )
            .prop_map(|(kind, entries)| ServerMessage::Placeables(Placeables { kind, entries })),
        proptest::collection::vec(
            any::<(u32, u8, u8)>().prop_map(|(vnum, races, level)| Wearable { vnum, races, level }),
            0..=400
        )
        .prop_map(|entries| ServerMessage::Wearables(Wearables { entries })),
    ]
}

fn party_message() -> impl Strategy<Value = ServerMessage> {
    let member = (
        (any::<u16>(), text(24), any::<u32>(), any::<u8>()),
        (any::<u8>(), any::<u8>(), any::<u16>(), any::<u8>()),
    )
        .prop_map(
            |((member, name, vid, level), (health, role, bonus, experience))| PartyMember {
                member,
                name,
                vid,
                level,
                health,
                role,
                bonus,
                experience,
            },
        )
        .boxed();
    prop_oneof![
        (text(24), any::<bool>())
            .prop_map(|(name, join)| ServerMessage::PartyAsked(PartyAsked { name, join })),
        (text(24), any::<u8>())
            .prop_map(|(name, notice)| ServerMessage::PartyNotice(PartyNotice { name, notice })),
        (
            any::<u16>(),
            any::<u8>(),
            proptest::collection::vec(member.clone(), 0..=8)
        )
            .prop_map(|(you, share, members)| ServerMessage::Party(Party {
                you,
                share,
                members
            })),
        member.prop_map(|member| ServerMessage::PartyMemberChanged(PartyMemberChanged { member })),
        (any::<u16>(), any::<u8>()).prop_map(|(member, health)| ServerMessage::PartyMemberHealth(
            PartyMemberHealth { member, health }
        )),
        any::<u16>().prop_map(|member| ServerMessage::PartyMemberLeft(PartyMemberLeft { member })),
        any::<u8>().prop_map(|reason| ServerMessage::PartyEnded(PartyEnded { reason })),
        any::<u8>().prop_map(|share| ServerMessage::PartyShare(PartyShare { share })),
        proptest::collection::vec(any::<u8>(), 0..=8)
            .prop_map(|roles| ServerMessage::PartyRoles(PartyRoles { roles })),
    ]
}

fn guild_message() -> impl Strategy<Value = ServerMessage> {
    let member = (
        (any::<u16>(), text(24), any::<u8>()),
        any::<(u8, u8, bool)>(),
    )
        .prop_map(
            |((member, name, class), (level, rank, online))| GuildMember {
                member,
                name,
                class,
                level,
                rank,
                online,
            },
        )
        .boxed();
    let rank = (text(24), any::<u8>())
        .prop_map(|(name, rights)| GuildRank { name, rights })
        .boxed();
    let post = (any::<u32>(), text(24), text(200), any::<bool>()).prop_map(
        |(post, writer, text, announcement)| GuildPost {
            post,
            writer,
            text,
            announcement,
        },
    );
    prop_oneof![
        any::<(u32, u8, u32)>().prop_map(|(vid, level, gold)| {
            ServerMessage::GuildOffer(GuildOffer { vid, level, gold })
        }),
        (
            any::<u32>(),
            text(24),
            proptest::collection::vec(any::<u8>(), 0..=768)
        )
            .prop_map(|(guild, name, mark)| ServerMessage::GuildShown(GuildShown {
                guild,
                name,
                mark
            })),
        (
            any::<(u32, u16, u8)>(),
            proptest::collection::vec(rank.clone(), 0..=15),
            proptest::collection::vec(member.clone(), 0..=20)
        )
            .prop_map(|((guild, you, most), ranks, members)| {
                ServerMessage::Guild(Guild {
                    guild,
                    you,
                    most,
                    ranks,
                    members,
                })
            }),
        member.prop_map(|member| ServerMessage::GuildMemberChanged(GuildMemberChanged { member })),
        any::<(u16, bool)>().prop_map(|(member, removed)| {
            ServerMessage::GuildMemberLeft(GuildMemberLeft { member, removed })
        }),
        any::<u8>().prop_map(|reason| ServerMessage::GuildEnded(GuildEnded { reason })),
        (any::<u8>(), rank).prop_map(|(rank, now)| ServerMessage::GuildRankChanged(
            GuildRankChanged { rank, now }
        )),
        proptest::collection::vec(post, 0..=12)
            .prop_map(|posts| ServerMessage::GuildBoard(GuildBoard { posts })),
        (text(24), text(24))
            .prop_map(|(name, guild)| ServerMessage::GuildAsked(GuildAsked { name, guild })),
        (text(24), any::<u8>())
            .prop_map(|(name, notice)| ServerMessage::GuildNotice(GuildNotice { name, notice })),
    ]
}

fn guild_order() -> impl Strategy<Value = ClientMessage> {
    prop_oneof![
        (any::<u32>(), text(24))
            .prop_map(|(vid, name)| ClientMessage::FoundGuild(FoundGuild { vid, name })),
        any::<u32>().prop_map(|vid| ClientMessage::InviteToGuild(InviteToGuild { vid })),
        (text(24), any::<bool>())
            .prop_map(|(name, accept)| ClientMessage::AnswerGuild(AnswerGuild { name, accept })),
        Just(ClientMessage::LeaveGuild(LeaveGuild)),
        Just(ClientMessage::DisbandGuild(DisbandGuild)),
        any::<u16>().prop_map(|member| ClientMessage::RemoveFromGuild(RemoveFromGuild { member })),
        any::<(u16, u8)>().prop_map(|(member, rank)| {
            ClientMessage::SetMemberRank(SetMemberRank { member, rank })
        }),
        (any::<u8>(), text(24), any::<u8>()).prop_map(|(rank, name, rights)| {
            ClientMessage::SetGuildRank(SetGuildRank { rank, name, rights })
        }),
        (text(200), any::<bool>()).prop_map(|(text, announcement)| {
            ClientMessage::PostToGuild(PostToGuild { text, announcement })
        }),
        any::<u32>().prop_map(|post| ClientMessage::RemoveGuildPost(RemoveGuildPost { post })),
        proptest::collection::vec(any::<u8>(), 0..=768)
            .prop_map(|mark| ClientMessage::SetGuildMark(SetGuildMark { mark })),
    ]
}

fn upgrade_offer_message() -> impl Strategy<Value = ServerMessage> {
    (
        (
            proptest::option::of(any::<u32>()),
            proptest::option::of(any::<u16>()),
            any::<u16>(),
            any::<u32>(),
            any::<u32>(),
        ),
        (
            any::<u32>(),
            proptest::collection::vec((any::<u32>(), any::<u8>()), 0..=4),
            any::<u8>(),
            any::<u8>(),
        ),
    )
        .prop_map(
            |((smith, scroll, slot, vnum, next), (gold, items, chance, on_fail))| {
                ServerMessage::UpgradeOffer(UpgradeOffer {
                    smith,
                    scroll,
                    slot,
                    vnum,
                    next,
                    gold,
                    items: items
                        .into_iter()
                        .map(|(vnum, count)| UpgradeCost { vnum, count })
                        .collect(),
                    chance,
                    on_fail,
                })
            },
        )
}

fn mount_offer() -> impl Strategy<Value = MountOffer> {
    (
        (
            any::<u8>(),
            any::<u8>(),
            any::<u16>(),
            any::<u8>(),
            any::<u16>(),
        ),
        (any::<u8>(), any::<u32>(), any::<u8>()),
        proptest::collection::vec((any::<u32>(), any::<u8>()), 0..=8),
    )
        .prop_map(
            |(
                (level, grade, look, move_speed, stamina),
                (rider_level, gold, skill_points),
                items,
            )| {
                MountOffer {
                    level,
                    grade,
                    look,
                    move_speed,
                    stamina,
                    rider_level,
                    gold,
                    items: items
                        .into_iter()
                        .map(|(vnum, count)| MountCost { vnum, count })
                        .collect(),
                    skill_points,
                }
            },
        )
}

fn any_loot() -> impl Strategy<Value = Loot> {
    (
        any::<(u32, u32, u32)>(),
        proptest::collection::vec(
            any::<(u32, u8, u32)>().prop_map(|(vnum, count, chance)| LootDrop {
                vnum,
                count,
                chance,
            }),
            0..=100,
        ),
    )
        .prop_map(|((gold_least, gold_most, gold_chance), drops)| Loot {
            gold_least,
            gold_most,
            gold_chance,
            drops,
        })
}

fn any_start() -> impl Strategy<Value = Start> {
    (
        any::<(u8, u32)>(),
        proptest::collection::vec(
            any::<(u32, u8, u8, bool)>().prop_map(|(vnum, count, races, worn)| StartItem {
                vnum,
                count,
                races,
                worn,
            }),
            0..=90,
        ),
    )
        .prop_map(|((level, gold), items)| Start { level, gold, items })
}

fn placement() -> impl Strategy<Value = Placement> {
    (
        any::<(u32, u8, u32, i32, i32)>(),
        proptest::option::of(any::<u16>()),
        any::<(u8, u16, u32)>(),
    )
        .prop_map(
            |((id, kind, number, x, y), rotation, (count, radius, respawn))| Placement {
                id,
                kind,
                number,
                x,
                y,
                rotation,
                count,
                radius,
                respawn,
            },
        )
}

fn client_message() -> impl Strategy<Value = ClientMessage> {
    prop_oneof![
        (any::<u16>(), text(64))
            .prop_map(|(protocol, build)| ClientMessage::Hello(Hello { protocol, build })),
        (text(64), proptest::collection::vec(any::<u8>(), 0..=32)).prop_map(
            |(username, ticket)| ClientMessage::TicketLogin(TicketLogin { username, ticket })
        ),
        (any::<u8>(), text(64), any::<u8>(), any::<Option<u8>>()).prop_map(
            |(slot, name, class, empire)| ClientMessage::CreateCharacter(CreateCharacter {
                slot,
                name,
                class,
                empire,
            })
        ),
        (any::<u8>(), text(512))
            .prop_map(|(kind, text)| ClientMessage::SendChat(SendChat { kind, text })),
        (any::<u8>(), any::<Option<u32>>())
            .prop_map(|(skill, target)| ClientMessage::UseSkill(UseSkill { skill, target })),
        any::<bool>().prop_map(|town| ClientMessage::Restart(Restart { town })),
        Just(ClientMessage::StartSignIn(StartSignIn)),
        Just(ClientMessage::LeaveGame(LeaveGame)),
        any::<u8>().prop_map(|point| ClientMessage::RaiseStatus(RaiseStatus { point })),
        any::<u32>().prop_map(|vid| ClientMessage::LearnSkillGroup(LearnSkillGroup { vid })),
        (any::<u16>(), any::<u8>()).prop_map(|(slot, skill)| ClientMessage::UseItemOnSkill(
            UseItemOnSkill { slot, skill }
        )),
        (text(24), text(512))
            .prop_map(|(name, text)| ClientMessage::SendWhisper(SendWhisper { name, text })),
        prop_oneof![
            any::<u32>().prop_map(|vid| ClientMessage::InviteToParty(InviteToParty { vid })),
            any::<u32>().prop_map(|vid| ClientMessage::AskToJoinParty(AskToJoinParty { vid })),
            (text(24), any::<bool>()).prop_map(|(name, accept)| ClientMessage::AnswerParty(
                AnswerParty { name, accept }
            )),
            Just(ClientMessage::LeaveParty(LeaveParty)),
            any::<u16>()
                .prop_map(|member| ClientMessage::RemoveFromParty(RemoveFromParty { member })),
            (any::<u16>(), any::<u8>()).prop_map(|(member, role)| ClientMessage::SetPartyRole(
                SetPartyRole { member, role }
            )),
            any::<u8>().prop_map(|share| ClientMessage::SetPartyShare(SetPartyShare { share })),
        ],
        prop_oneof![
            any::<(u8, u32)>().prop_map(|(emote, vid)| ClientMessage::Emote(Emote { emote, vid })),
            (text(24), any::<(u8, bool)>()).prop_map(|(name, (emote, accept))| {
                ClientMessage::AnswerEmote(AnswerEmote {
                    name,
                    emote,
                    accept,
                })
            }),
            any::<u8>().prop_map(|refusals| ClientMessage::SetRefusals(SetRefusals { refusals })),
            Just(ClientMessage::CloseStoreroom(CloseStoreroom)),
            Just(ClientMessage::CloseStall(CloseStall)),
            any::<u32>().prop_map(|vid| ClientMessage::AskToDuel(AskToDuel { vid })),
            any::<(u32, u8)>().prop_map(|(stall, place)| {
                ClientMessage::BuyFromStall(BuyFromStall { stall, place })
            }),
            (
                any::<u16>(),
                text(25),
                proptest::collection::vec(any::<(u8, u16, u32, u8, u32)>(), 0..=40),
            )
                .prop_map(|(slot, name, goods)| {
                    let goods = goods.into_iter();
                    let goods = goods.map(|(place, slot, vnum, count, price)| StallOffer {
                        place,
                        slot,
                        vnum,
                        count,
                        price,
                    });
                    ClientMessage::OpenStall(OpenStall {
                        slot,
                        name,
                        goods: goods.collect(),
                    })
                }),
        ],
        text(24).prop_map(|name| ClientMessage::AskFriend(AskFriend { name })),
        (text(24), any::<bool>())
            .prop_map(|(name, accept)| ClientMessage::AnswerFriend(AnswerFriend { name, accept })),
        text(24).prop_map(|name| ClientMessage::RemoveFriend(RemoveFriend { name })),
        any::<bool>().prop_map(|ride| ClientMessage::RideMount(RideMount { ride })),
        any::<u32>().prop_map(|vid| ClientMessage::TrainMount(TrainMount { vid })),
        (any::<u32>(), any::<u16>())
            .prop_map(|(vid, slot)| ClientMessage::GiveItem(GiveItem { vid, slot })),
        (any::<u16>(), any::<u16>())
            .prop_map(|(slot, onto)| ClientMessage::UseItemOnItem(UseItemOnItem { slot, onto })),
        any::<(u16, u32, u16, u32)>().prop_map(|(slot, used, onto, vnum)| {
            ClientMessage::ChangeSockets(ChangeSockets {
                slot,
                used,
                onto,
                vnum,
            })
        }),
        any::<(u16, u32, u16, u32)>().prop_map(|(slot, used, onto, vnum)| {
            ClientMessage::ChangeBonuses(ChangeBonuses {
                slot,
                used,
                onto,
                vnum,
            })
        }),
        any::<u16>().prop_map(|angle| ClientMessage::Cast(Cast { angle })),
        Just(ClientMessage::ReelIn(ReelIn)),
        placement().prop_map(|placement| ClientMessage::Place(Place { placement })),
        any::<(u32, u8, i32, i32)>().prop_map(|(vnum, count, x, y)| {
            ClientMessage::LayItem(LayItem { vnum, count, x, y })
        }),
        any::<(u8, u32)>()
            .prop_map(|(kind, number)| ClientMessage::AskEconomy(AskEconomy { kind, number })),
        (
            any::<u32>(),
            proptest::option::of(proptest::collection::vec(
                any::<(u32, u8, Option<u32>)>().prop_map(|(vnum, count, price)| ShopOffer {
                    vnum,
                    count,
                    price
                }),
                0..=40
            ))
        )
            .prop_map(|(npc, offers)| ClientMessage::SetShop(SetShop { npc, offers })),
        (any::<u32>(), proptest::option::of(any_loot()))
            .prop_map(|(monster, loot)| ClientMessage::SetLoot(SetLoot { monster, loot })),
        proptest::option::of(any_start())
            .prop_map(|start| ClientMessage::SetStart(SetStart { start })),
        any::<u32>().prop_map(|id| ClientMessage::Unplace(Unplace { id })),
        (
            any::<[u8; 32]>(),
            proptest::collection::vec(any::<u8>(), 64)
        )
            .prop_map(|(public_key, signature)| ClientMessage::KeyLogin(KeyLogin {
                public_key,
                signature: signature.try_into().unwrap_or([0; 64]),
            })),
        (
            proptest::option::of(any::<u32>()),
            proptest::option::of(any::<u16>()),
            any::<u16>(),
            any::<u32>()
        )
            .prop_map(
                |(smith, scroll, slot, vnum)| ClientMessage::Upgrade(Upgrade {
                    smith,
                    scroll,
                    slot,
                    vnum
                })
            ),
        (text(16), text(4096), text(128), text(64)).prop_map(
            |(provider, code, verifier, redirect)| ClientMessage::ProviderLogin(ProviderLogin {
                provider,
                code,
                verifier,
                redirect,
            })
        ),
        guild_order(),
        (any::<(u8, u8, u16, i32, i32, u32)>()).prop_map(|(kind, argument, angle, x, y, time)| {
            ClientMessage::CharacterMove(CharacterMove {
                kind,
                argument,
                angle,
                x,
                y,
                time,
            })
        }),
    ]
}

proptest! {
    #[test]
    fn server_messages_round_trip(message in server_message()) {
        let bytes = message.to_bytes().unwrap();
        prop_assert_eq!(ServerMessage::decode(&bytes), Ok(message));
    }

    #[test]
    fn client_messages_round_trip(message in client_message()) {
        let bytes = message.to_bytes().unwrap();
        prop_assert_eq!(ClientMessage::decode(&bytes), Ok(message));
    }

    /// Any bytes: no panic, and what decodes encodes back to the same bytes
    /// (one encoding per message, so nothing can hide in a second one).
    #[test]
    fn decoding_is_safe_and_exact(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
        if let Ok(message) = ServerMessage::decode(&bytes) {
            prop_assert_eq!(message.to_bytes().unwrap(), bytes.clone());
        }
        if let Ok(message) = ClientMessage::decode(&bytes) {
            prop_assert_eq!(message.to_bytes().unwrap(), bytes);
        }
    }

    /// Valid messages with bytes changed: no panic, and the same rule.
    #[test]
    fn damaged_messages_are_safe(
        message in server_message(),
        changes in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..4),
    ) {
        let mut bytes = message.to_bytes().unwrap();
        for (at, value) in changes {
            let at = at.index(bytes.len());
            bytes[at] = value;
        }
        if let Ok(message) = ServerMessage::decode(&bytes) {
            prop_assert_eq!(message.to_bytes().unwrap(), bytes);
        }
    }

    /// A stream of frames cut anywhere comes out whole.
    #[test]
    fn streams_deframe_wherever_they_are_cut(
        messages in proptest::collection::vec(server_message(), 1..6),
        cuts in proptest::collection::vec(1usize..500, 0..20),
    ) {
        let stream: Vec<u8> = messages
            .iter()
            .flat_map(|m| frame(&m.to_bytes().unwrap(), MAX).unwrap())
            .collect();
        let mut deframer = Deframer::new(MAX);
        let mut got = Vec::new();
        let mut rest = stream.as_slice();
        for cut in cuts {
            let (part, tail) = rest.split_at(cut.min(rest.len()));
            deframer.push(part);
            rest = tail;
            while let Some(bytes) = deframer.next_frame().unwrap() {
                got.push(ServerMessage::decode(&bytes).unwrap());
            }
        }
        deframer.push(rest);
        while let Some(bytes) = deframer.next_frame().unwrap() {
            got.push(ServerMessage::decode(&bytes).unwrap());
        }
        prop_assert_eq!(got, messages);
    }
}

#[test]
fn emotes() {
    let wire = concat(&[
        &[0x06],                   // frame length = 6
        &[0x43],                   // id = 67
        &[0x33],                   // emote = 51 (with another player)
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
    ]);
    let emote = Emote {
        emote: 51,
        vid: 10_000,
    };
    check_c2s(ClientMessage::Emote(emote), &wire);
    let wire = concat(&[
        &[0x08],       // frame length = 8
        &[0x44],       // id = 68
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x33], // emote = 51
        &[0x01], // accept = true
    ]);
    let answer = AnswerEmote {
        name: "Ann".into(),
        emote: 51,
        accept: true,
    };
    check_c2s(ClientMessage::AnswerEmote(answer), &wire);
    let wire = [
        0x02, // frame length = 2
        0x45, // id = 69
        0x11, // refusals = 1 (to trade) and 16 (whispers)
    ];
    let refusals = SetRefusals { refusals: 17 };
    check_c2s(ClientMessage::SetRefusals(refusals), &wire);
}

#[test]
fn emotes_as_the_server_tells_of_them() {
    let wire = concat(&[
        &[0x16],                   // frame length = 22
        &[0x53],                   // id = 83
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
        &[0x33],                   // emote = 51
        &[0x11, 0x27, 0x00, 0x00], // other = 10001
        &[0x00, 0x71, 0x02, 0x00], // x = 160000
        &[0x9C, 0xFF, 0xFF, 0xFF], // y = -100
        &[0xF4, 0x01, 0x00, 0x00], // walk = 500
    ]);
    let emote = EntityEmote {
        vid: 10_000,
        emote: 51,
        other: 10_001,
        x: 160_000,
        y: -100,
        walk: 500,
    };
    check_s2c(ServerMessage::EntityEmote(emote), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x54],       // id = 84
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x35], // emote = 53
    ]);
    let asked = EmoteAsked {
        name: "Ann".into(),
        emote: 53,
    };
    check_s2c(ServerMessage::EmoteAsked(asked), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x55],       // id = 85
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x09], // notice = 9 (they take no such requests)
    ]);
    let notice = EmoteNotice {
        name: "Bob".into(),
        notice: 9,
    };
    check_s2c(ServerMessage::EmoteNotice(notice), &wire);
}

#[test]
fn closing_the_storeroom() {
    let wire = [
        0x01, // frame length = 1
        0x46, // id = 70
    ];
    check_c2s(ClientMessage::CloseStoreroom(CloseStoreroom), &wire);
}

#[test]
fn a_storeroom_opened_and_closed() {
    let wire = [
        0x07, // frame length = 7
        0x56, // id = 86
        0x2A, 0x00, 0x00, 0x00, // vid = 42
        0x03, // pages = 3
        0x02, // takes = 2
    ];
    let opened = StoreroomOpened {
        vid: 42,
        pages: 3,
        takes: 2,
    };
    check_s2c(ServerMessage::StoreroomOpened(opened), &wire);
    let wire = [
        0x01, // frame length = 1
        0x57, // id = 87
    ];
    check_s2c(ServerMessage::StoreroomClosed(StoreroomClosed), &wire);
}

#[test]
fn a_players_shop_as_its_owner_opens_and_closes_it() {
    let wire = [
        0x19, // frame length = 25
        0x47, // id = 71
        0x05, 0x01, // slot = 261
        0x06, 0x00, // name length = 6
        b'S', b't', b'o', b'n', b'e', b's', // name
        0x01, 0x00, // goods = 1
        0x07, // place = 7
        0x02, 0x00, // slot = 2
        0x7D, 0x69, 0x00, 0x00, // vnum = 27005
        0x14, // count = 20
        0x10, 0x27, 0x00, 0x00, // price = 10000
    ];
    let open = OpenStall {
        slot: 261,
        name: "Stones".to_owned(),
        goods: vec![StallOffer {
            place: 7,
            slot: 2,
            vnum: 27_005,
            count: 20,
            price: 10_000,
        }],
    };
    check_c2s(ClientMessage::OpenStall(open), &wire);
    let wire = [
        0x01, // frame length = 1
        0x48, // id = 72
    ];
    check_c2s(ClientMessage::CloseStall(CloseStall), &wire);
    let wire = [
        0x03, // frame length = 3
        0x58, // id = 88
        0x05, 0x01, // slot = 261
    ];
    let slot = 261;
    check_s2c(ServerMessage::StallSetUp(StallSetUp { slot }), &wire);
}

#[test]
fn a_players_shop_as_others_see_it_and_buy_from_it() {
    let wire = [
        0x0C, // frame length = 12
        0x59, // id = 89
        0x2A, 0x00, 0x00, 0x00, // vid = 42
        0x30, 0x75, // look = 30000
        0x03, 0x00, // name length = 3
        b'A', b'n', b'n', // name
    ];
    let shown = EntityStall {
        vid: 42,
        look: 30_000,
        name: "Ann".to_owned(),
    };
    check_s2c(ServerMessage::EntityStall(shown), &wire);
    let wire = [
        0x26, // frame length = 38
        0x5A, // id = 90
        0x07, 0x00, 0x00, 0x00, // stall = 7
        0x2A, 0x00, 0x00, 0x00, // vid = 42
        0x01, 0x00, // goods = 1
        0x02, // place = 2
        0x13, 0x00, 0x00, 0x00, // vnum = 19
        0x01, // count = 1
        0x2C, 0x01, 0x00, 0x00, // price = 300
        0x01, 0x00, 0x00, 0x00, // sockets[0] = 1
        0x00, 0x00, 0x00, 0x00, // sockets[1] = 0
        0x00, 0x00, 0x00, 0x00, // sockets[2] = 0
        0x01, 0x00, // bonuses = 1
        0x09, // kind = 9
        0x02, 0x01, // value = 258
    ];
    let opened = StallOpened {
        stall: 7,
        vid: 42,
        goods: vec![StallGood {
            place: 2,
            vnum: 19,
            count: 1,
            price: 300,
            sockets: [1, 0, 0],
            bonuses: vec![ItemBonus {
                kind: 9,
                value: 258,
            }],
        }],
    };
    check_s2c(ServerMessage::StallOpened(opened), &wire);
    let wire = [
        0x06, // frame length = 6
        0x49, // id = 73
        0x07, 0x00, 0x00, 0x00, // stall = 7
        0x02, // place = 2
    ];
    let buy = BuyFromStall { stall: 7, place: 2 };
    check_c2s(ClientMessage::BuyFromStall(buy), &wire);
    let wire = [
        0x06, // frame length = 6
        0x5B, // id = 91
        0x07, 0x00, 0x00, 0x00, // stall = 7
        0x02, // place = 2
    ];
    let sold = StallSold { stall: 7, place: 2 };
    check_s2c(ServerMessage::StallSold(sold), &wire);
    let wire = [
        0x05, // frame length = 5
        0x5C, // id = 92
        0x07, 0x00, 0x00, 0x00, // stall = 7
    ];
    check_s2c(ServerMessage::StallClosed(StallClosed { stall: 7 }), &wire);
}

#[test]
fn a_guild_founded_and_joined() {
    let wire = concat(&[
        &[0x0D],                   // frame length = 13
        &[0x4B],                   // id = 75
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
        &[0x06, 0x00],             // name: 6 bytes
        b"Wolves",
    ]);
    let found = FoundGuild {
        vid: 10_000,
        name: "Wolves".into(),
    };
    check_c2s(ClientMessage::FoundGuild(found), &wire);
    let wire = concat(&[
        &[0x05],                   // frame length = 5
        &[0x4C],                   // id = 76
        &[0x10, 0x27, 0x00, 0x00], // vid = 10000
    ]);
    let invite = InviteToGuild { vid: 10_000 };
    check_c2s(ClientMessage::InviteToGuild(invite), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x4D],       // id = 77
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x01], // accept = true
    ]);
    let answer = AnswerGuild {
        name: "Ann".into(),
        accept: true,
    };
    check_c2s(ClientMessage::AnswerGuild(answer), &wire);
    let wire = [
        0x0A, // frame length = 10
        0x5E, // id = 94
        0x10, 0x27, 0x00, 0x00, // vid = 10000
        0x28, // level = 40
        0x40, 0x0D, 0x03, 0x00, // gold = 200000
    ];
    let offer = GuildOffer {
        vid: 10_000,
        level: 40,
        gold: 200_000,
    };
    check_s2c(ServerMessage::GuildOffer(offer), &wire);
    let wire = concat(&[
        &[0x0E],       // frame length = 14
        &[0x66],       // id = 102
        &[0x03, 0x00], // name: 3 bytes
        b"Ann",
        &[0x06, 0x00], // guild: 6 bytes
        b"Wolves",
    ]);
    let asked = GuildAsked {
        name: "Ann".into(),
        guild: "Wolves".into(),
    };
    check_s2c(ServerMessage::GuildAsked(asked), &wire);
    let wire = concat(&[
        &[0x07],       // frame length = 7
        &[0x67],       // id = 103
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x08], // notice = 8 (declined)
    ]);
    let notice = GuildNotice {
        name: "Bob".into(),
        notice: 8,
    };
    check_s2c(ServerMessage::GuildNotice(notice), &wire);
}

#[test]
fn a_guilds_orders() {
    let wire = [0x01, 0x4E]; // frame length = 1, id = 78
    check_c2s(ClientMessage::LeaveGuild(LeaveGuild), &wire);
    let wire = [0x01, 0x4F]; // frame length = 1, id = 79
    check_c2s(ClientMessage::DisbandGuild(DisbandGuild), &wire);
    let wire = [
        0x03, // frame length = 3
        0x50, // id = 80
        0x02, 0x01, // member = 258
    ];
    let remove = RemoveFromGuild { member: 258 };
    check_c2s(ClientMessage::RemoveFromGuild(remove), &wire);
    let wire = [
        0x04, // frame length = 4
        0x51, // id = 81
        0x02, 0x01, // member = 258
        0x0F, // rank = 15
    ];
    let rank = SetMemberRank {
        member: 258,
        rank: 15,
    };
    check_c2s(ClientMessage::SetMemberRank(rank), &wire);
    let wire = concat(&[
        &[0x0B],       // frame length = 11
        &[0x52],       // id = 82
        &[0x03],       // rank = 3
        &[0x06, 0x00], // name: 6 bytes
        b"Scouts",
        &[0x05], // rights = 5 (invite, announce)
    ]);
    let set = SetGuildRank {
        rank: 3,
        name: "Scouts".into(),
        rights: 5,
    };
    check_c2s(ClientMessage::SetGuildRank(set), &wire);
    let wire = concat(&[
        &[0x06],       // frame length = 6
        &[0x53],       // id = 83
        &[0x02, 0x00], // text: 2 bytes
        b"hi",
        &[0x01], // announcement = true
    ]);
    let post = PostToGuild {
        text: "hi".into(),
        announcement: true,
    };
    check_c2s(ClientMessage::PostToGuild(post), &wire);
    let wire = [
        0x05, // frame length = 5
        0x54, // id = 84
        0x10, 0x27, 0x00, 0x00, // post = 10000
    ];
    let remove = RemoveGuildPost { post: 10_000 };
    check_c2s(ClientMessage::RemoveGuildPost(remove), &wire);
    let wire = [
        0x07, // frame length = 7
        0x55, // id = 85
        0x04, 0x00, 0x01, 0x02, 0x03, 0xFF, // mark: 4 bytes
    ];
    let mark = SetGuildMark {
        mark: vec![1, 2, 3, 255],
    };
    check_c2s(ClientMessage::SetGuildMark(mark), &wire);
}

/// A member of a guild, and its bytes.
fn guild_member() -> (GuildMember, Vec<u8>) {
    let bytes = concat(&[
        &[0x02, 0x00], // member = 2
        &[0x03, 0x00], // name: 3 bytes
        b"Bob",
        &[0x05], // class = 5
        &[0x1E], // level = 30
        &[0x0F], // rank = 15
        &[0x01], // online = true
    ]);
    let member = GuildMember {
        member: 2,
        name: "Bob".into(),
        class: 5,
        level: 30,
        rank: 15,
        online: true,
    };
    (member, bytes)
}

#[test]
fn our_guild_as_the_server_tells_it() {
    let (member, bytes) = guild_member();
    let rank_bytes = concat(&[
        &[0x06, 0x00], // name: 6 bytes
        b"Leader",
        &[0x07], // rights = 7 (all)
    ]);
    let rank = GuildRank {
        name: "Leader".into(),
        rights: 7,
    };
    let wire = concat(&[
        &[0x20],                   // frame length = 32
        &[0x60],                   // id = 96
        &[0x09, 0x00, 0x00, 0x00], // guild = 9
        &[0x02, 0x00],             // you = 2
        &[0x20],                   // most = 32
        &[0x01, 0x00],             // ranks: 1
        &rank_bytes,
        &[0x01, 0x00], // members: 1
        &bytes,
    ]);
    let guild = Guild {
        guild: 9,
        you: 2,
        most: 32,
        ranks: vec![rank.clone()],
        members: vec![member.clone()],
    };
    check_s2c(ServerMessage::Guild(guild), &wire);
    let wire = concat(&[
        &[0x0C], // frame length = 12
        &[0x61], // id = 97
        &bytes,
    ]);
    let changed = GuildMemberChanged { member };
    check_s2c(ServerMessage::GuildMemberChanged(changed), &wire);
    let wire = [
        0x04, // frame length = 4
        0x62, // id = 98
        0x02, 0x00, // member = 2
        0x01, // removed = true
    ];
    let left = GuildMemberLeft {
        member: 2,
        removed: true,
    };
    check_s2c(ServerMessage::GuildMemberLeft(left), &wire);
    let wire = [0x02, 0x63, 0x01]; // frame length = 2, id = 99, reason = 1
    let ended = GuildEnded { reason: 1 };
    check_s2c(ServerMessage::GuildEnded(ended), &wire);
    let wire = concat(&[
        &[0x0B], // frame length = 11
        &[0x64], // id = 100
        &[0x01], // rank = 1
        &rank_bytes,
    ]);
    let changed = GuildRankChanged { rank: 1, now: rank };
    check_s2c(ServerMessage::GuildRankChanged(changed), &wire);
}

#[test]
fn a_guilds_mark_and_board() {
    let wire = concat(&[
        &[0x13],                   // frame length = 19
        &[0x5F],                   // id = 95
        &[0x09, 0x00, 0x00, 0x00], // guild = 9
        &[0x06, 0x00],             // name: 6 bytes
        b"Wolves",
        &[0x04, 0x00, 0x01, 0x02, 0x03, 0xFF], // mark: 4 bytes
    ]);
    let shown = GuildShown {
        guild: 9,
        name: "Wolves".into(),
        mark: vec![1, 2, 3, 255],
    };
    check_s2c(ServerMessage::GuildShown(shown), &wire);
    let wire = concat(&[
        &[0x11],                   // frame length = 17
        &[0x65],                   // id = 101
        &[0x01, 0x00],             // posts: 1
        &[0x10, 0x27, 0x00, 0x00], // post = 10000
        &[0x03, 0x00],             // writer: 3 bytes
        b"Ann",
        &[0x02, 0x00], // text: 2 bytes
        b"hi",
        &[0x00], // announcement = false
    ]);
    let board = GuildBoard {
        posts: vec![GuildPost {
            post: 10_000,
            writer: "Ann".into(),
            text: "hi".into(),
            announcement: false,
        }],
    };
    check_s2c(ServerMessage::GuildBoard(board), &wire);
}

#[test]
fn a_duel() {
    let wire = [
        0x05, // frame length = 5
        0x4A, // id = 74
        0x10, 0x27, 0x00, 0x00, // vid = 10000
    ];
    let ask = AskToDuel { vid: 10_000 };
    check_c2s(ClientMessage::AskToDuel(ask), &wire);
    let wire = [
        0x0C, // frame length = 12
        0x5D, // id = 93
        0x10, 0x27, 0x00, 0x00, // vid = 10000
        0x03, 0x00, b'B', b'o', b'b', // name = "Bob"
        0x04, // stage = 4 (we may take revenge)
        0x00, // why = 0
    ];
    let lost = Duel {
        vid: 10_000,
        name: "Bob".to_owned(),
        stage: 4,
        why: 0,
    };
    check_s2c(ServerMessage::Duel(lost), &wire);
}

#[test]
fn the_fullest_players_shop_fits_the_frame_limits() {
    let offer = StallOffer {
        place: 39,
        slot: u16::MAX,
        vnum: u32::MAX,
        count: u8::MAX,
        price: u32::MAX,
    };
    let open = ClientMessage::OpenStall(OpenStall {
        slot: u16::MAX,
        name: "a".repeat(100),
        goods: vec![offer; 40],
    })
    .to_bytes()
    .unwrap();
    assert_eq!(open.len(), 587);
    assert!(frame(&open, MAX_CLIENT_FRAME).is_ok());
    let good = StallGood {
        place: 39,
        vnum: u32::MAX,
        count: u8::MAX,
        price: u32::MAX,
        sockets: [u32::MAX; 3],
        bonuses: vec![
            ItemBonus {
                kind: u8::MAX,
                value: u16::MAX
            };
            7
        ],
    };
    let opened = ServerMessage::StallOpened(StallOpened {
        stall: u32::MAX,
        vid: u32::MAX,
        goods: vec![good; 40],
    })
    .to_bytes()
    .unwrap();
    assert_eq!(opened.len(), 1_811);
    assert!(frame(&opened, MAX_SERVER_FRAME).is_ok());
}
