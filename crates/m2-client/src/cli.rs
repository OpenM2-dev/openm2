//! What `play` shares with `openm2 bot`, `status` and the viewers on the
//! command line: the server's flags over the settings file, window and
//! picture sizes, walks, captures, and the session's events printed as log
//! lines.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Args;
use m2_core::{Event, Millis, SessionError, ShopRefusal, WhisperKind, WhisperRefusal};
#[cfg(not(target_arch = "wasm32"))]
use m2_net::{Capture, NetConfig, Trust};
use m2_protocol::tls::KeyPin;

use crate::config::ClientConfig;
use crate::emotes::emote_name;

/// Largest screenshot side, in pixels.
pub const MAX_SIDE: u32 = 4096;

/// A size given as `WIDTHxHEIGHT`, each side from 1 to [`MAX_SIDE`].
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("`{text}` is not WIDTHxHEIGHT"))?;
    let side = |s: &str| {
        s.trim()
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=MAX_SIDE).contains(n))
            .ok_or_else(|| format!("`{s}` is not a side from 1 to {MAX_SIDE}"))
    };
    Ok((side(w)?, side(h)?))
}

/// The auth server's port when neither a flag nor the settings file says.
pub const AUTH_PORT: u16 = 11002;

/// The game server's port when neither a flag nor the settings file says.
pub const GAME_PORT: u16 = 13001;

/// Where the server is and how the client trusts it (`bot`, `play` and
/// `status`), from the flags over the settings file (`config.rs`).
/// [`ServerArgs::resolve`] fills in `host`, `auth_port` and `game_port`.
#[derive(Debug, Args)]
pub struct ServerArgs {
    /// The server's name or IP address (default: the settings file's). The
    /// client only ever connects to this host.
    #[arg(long = "host", value_name = "HOST")]
    host_arg: Option<String>,
    /// Auth server port (default: the settings file's, else 11002)
    #[arg(long = "auth-port", value_name = "PORT")]
    auth_port_arg: Option<u16>,
    /// Game server port (default: the settings file's, else 13001)
    #[arg(long = "game-port", value_name = "PORT")]
    game_port_arg: Option<u16>,
    /// The server's key, for a server with a self-signed certificate: its
    /// log prints it, and `openm2-server tls key` (default: the settings
    /// file's). Without it the server needs a certificate for --host from
    /// an authority the system trusts
    #[arg(long, env = "OPENM2_SERVER_KEY", value_name = "sha256:…")]
    pub server_key: Option<KeyPin>,
    /// The settings file (default: openm2.toml beside the program, when
    /// there is one)
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// The server's host, once resolved.
    #[arg(skip)]
    pub host: String,
    /// The auth server's port, once resolved.
    #[arg(skip)]
    pub auth_port: u16,
    /// The game server's port, once resolved.
    #[arg(skip)]
    pub game_port: u16,
    /// What the provider shows at every sign-in, once resolved (the
    /// settings file's `sign_in_prompt`).
    #[arg(skip)]
    pub sign_in_prompt: Option<m2_net::authorize::SignInPrompt>,
}

impl ServerArgs {
    /// Reads the settings file and fills in the server's host, ports and
    /// key from it where the flags (and `OPENM2_SERVER_KEY`) say nothing,
    /// and what the provider shows at a sign-in.
    /// Returns the file's settings, for the rest of the command.
    pub fn resolve(&mut self) -> Result<ClientConfig> {
        let config = self.for_flags(ClientConfig::load(self.config.as_deref())?);
        self.apply(&config)?;
        Ok(config)
    }

    /// The settings file as it goes with the flags: a `--host` naming
    /// another server than the file's takes nothing of the file's server,
    /// whose name, ports and key aren't its own.
    fn for_flags(&self, config: ClientConfig) -> ClientConfig {
        match (&self.host_arg, &config.host) {
            (Some(flag), Some(file)) if !flag.eq_ignore_ascii_case(file) => config.without_server(),
            _ => config,
        }
    }

    /// As [`ServerArgs::resolve`], for `play`, whose login screen lists the
    /// player's own servers too: without a host anywhere there is no game's
    /// server, `host` stays empty and the second value is false.
    pub fn resolve_for_list(&mut self) -> Result<(ClientConfig, bool)> {
        let config = self.for_flags(ClientConfig::load(self.config.as_deref())?);
        let named = self.host_arg.is_some() || config.host.is_some();
        if named {
            self.apply(&config)?;
        } else {
            self.fill(&config);
        }
        Ok((config, named))
    }

    /// Fills in the server from `config` under the flags.
    fn apply(&mut self, config: &ClientConfig) -> Result<()> {
        self.host = self
            .host_arg
            .clone()
            .or_else(|| config.host.clone())
            .context("which server? Give --host, or `host` in the settings file (openm2.toml)")?;
        self.fill(config);
        Ok(())
    }

    /// Fills in all but the host from `config` under the flags.
    fn fill(&mut self, config: &ClientConfig) {
        self.auth_port = self.auth_port_arg.or(config.auth_port).unwrap_or(AUTH_PORT);
        self.game_port = self.game_port_arg.or(config.game_port).unwrap_or(GAME_PORT);
        self.server_key = self.server_key.or(config.server_key);
        self.sign_in_prompt = config.sign_in_prompt;
    }

    /// Where the server is, with the key it holds, once resolved. In a
    /// browser's page the host is the server's WebSocket instead
    /// (`wss://HOST[:PORT]`), and the error says why it is not one.
    pub fn address(&self) -> Result<crate::servers::ServerAddress, String> {
        #[cfg(not(target_arch = "wasm32"))]
        return Ok(crate::servers::ServerAddress {
            host: self.host.clone(),
            auth_port: self.auth_port,
            game_port: self.game_port,
            key: self.server_key,
        });
        #[cfg(target_arch = "wasm32")]
        return crate::servers::ServerAddress::parse(&self.host);
    }

    /// The network driver's settings.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn net_config(&self) -> NetConfig {
        let trust = self.server_key.map_or(Trust::System, Trust::Pinned);
        let mut config = NetConfig::new(self.host.clone(), self.auth_port, self.game_port, trust);
        config.sign_in_prompt = self.sign_in_prompt;
        config
    }
}

/// `--walk` values: whole metres east and south.
pub fn parse_walk(text: &str) -> Result<(i32, i32), String> {
    let (x, y) = text
        .split_once(',')
        .ok_or_else(|| format!("`{text}` is not DX,DY"))?;
    let metres = |s: &str| {
        s.trim()
            .parse::<i32>()
            .ok()
            .filter(|m| m.abs() <= 10_000)
            .ok_or_else(|| format!("`{s}` is not a whole number of metres from -10000 to 10000"))
    };
    Ok((metres(x)?, metres(y)?))
}

/// A skill's level as words (`skills.md`): `not learned`, `level 5`,
/// `master M3`, `grand master G1`, `perfect master`.
pub fn skill_level_text(level: u8) -> String {
    match level {
        0 => "not learned".to_owned(),
        1..=19 => format!("level {level}"),
        20..=29 => format!("master M{}", level - 19),
        30..=39 => format!("grand master G{}", level - 29),
        _ => "perfect master".to_owned(),
    }
}

/// Server text, made safe to print: control characters are escaped, so a
/// server cannot send terminal escape sequences.
pub fn shown(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// The session's time as a log line starts with it: `[  12.345s]`.
pub fn stamp(now: Millis) -> String {
    format!("[{:>4}.{:03}s]", now.0 / 1000, now.0 % 1000)
}

/// Prints an event as a log line, the way `bot` and `play` show the session.
pub fn print_event(now: Millis, event: &Event) {
    write_event(&mut std::io::stdout().lock(), now, event);
}

/// As [`print_event`], on stderr: for a program whose stdout carries
/// something else (`openm2 agent`).
pub fn log_event(now: Millis, event: &Event) {
    write_event(&mut std::io::stderr().lock(), now, event);
}

fn write_event(out: &mut dyn std::io::Write, now: Millis, event: &Event) {
    /// A line of the log; one that can't be written is lost, as the rest
    /// of a log is then.
    macro_rules! line {
        ($($text:tt)*) => {{
            let _ = writeln!(out, $($text)*);
        }};
    }
    let at = stamp(now);
    match event {
        Event::Welcomed {
            server,
            protocol,
            name,
        } => line!("{at} {server}: {} speaks protocol {protocol}", shown(name)),
        Event::Phase { server, phase } => line!("{at} {server}: phase {phase:?}"),
        Event::SignInOptions(offer) => line!(
            "{at} auth: {} provider(s){}{}",
            offer.providers.len(),
            offer
                .providers
                .iter()
                .map(|p| format!(" {} ({})", shown(&p.id), shown(&p.name)))
                .collect::<String>(),
            if offer.key { ", and devices' keys" } else { "" }
        ),
        Event::LoggedIn => line!("{at} auth: logged in"),
        Event::CharacterList(list) => {
            line!("{at} game: {} character(s)", list.len());
            for c in list {
                line!(
                    "{at}   slot {}: {} (level {})",
                    c.slot,
                    shown(&c.name),
                    c.level
                );
            }
        }
        Event::Creating {
            name,
            class,
            empire,
        } => {
            let empire = match empire {
                Some(empire) => format!(" in {empire:?}"),
                None => String::new(),
            };
            line!("{at} game: creating {} ({class:?}){empire}", shown(name));
        }
        Event::Created(c) => line!("{at} game: created {} in slot {}", shown(&c.name), c.slot),
        Event::CreateRefused { error } => {
            line!(
                "{at} game: {}",
                SessionError::CreateRefused { error: *error }
            );
        }
        Event::Selected { slot, name } => {
            line!("{at} game: playing slot {slot}: {}", shown(name));
        }
        Event::EnteredGame(me) => match me {
            Some(me) => line!("{at} game: entered as {} (vid {})", shown(&me.name), me.vid),
            None => line!("{at} game: entered"),
        },
        Event::LeftGame => line!("{at} game: left the game for the character list"),
        Event::EntityAppeared {
            vid,
            kind,
            race,
            at: point,
        } => line!(
            "{at} {kind:?} {race} (vid {vid}) appeared at ({}, {})",
            point.x,
            point.y
        ),
        Event::EntityLeft { vid } => line!("{at} vid {vid} left"),
        Event::GroundItemAppeared {
            vid,
            vnum,
            at: point,
        } => line!(
            "{at} item {vnum} (vid {vid}) lies at ({}, {})",
            point.x,
            point.y
        ),
        Event::GroundItemLeft { vid } => line!("{at} item vid {vid} is gone from the ground"),
        Event::ShopOpened { vid } => line!("{at} the shop of vid {vid} opened"),
        Event::ShopClosed => line!("{at} the shop closed"),
        Event::ShopRefused(ShopRefusal::NotEnoughGold) => {
            line!("{at} shop: not enough gold");
        }
        Event::ShopRefused(ShopRefusal::BagFull) => line!("{at} shop: no room in the bag"),
        Event::ShopRefused(ShopRefusal::Sold) => line!("{at} shop: sold already"),
        Event::ShopRefused(ShopRefusal::OwnerTooRich) => {
            line!("{at} shop: its owner can carry no more gold");
        }
        Event::ShopRefused(ShopRefusal::Other(reason)) => {
            line!("{at} shop: refused (reason {reason})");
        }
        Event::StallSetUp { slot } => {
            line!("{at} the item in slot {slot} opens a shop of our own");
        }
        Event::StallShown { vid, open } => {
            let what = if *open { "opened" } else { "closed" };
            line!("{at} vid {vid} {what} a shop of its own");
        }
        Event::StallSold { place } => line!("{at} place {place} of the shop is sold"),
        Event::StallClosed { vid } => line!("{at} the shop of player vid {vid} closed"),
        Event::Duel { vid, stage, .. } => line!("{at} duel with vid {vid}: {stage:?}"),
        Event::DuelOver { vid, why, .. } => line!("{at} duel with vid {vid} is over: {why:?}"),
        Event::TeacherOpened { vid } => line!("{at} the teacher vid {vid} opened"),
        Event::TeacherClosed => line!("{at} the teacher closed"),
        Event::SkillChoiceOpened { slot } => {
            line!("{at} the item in slot {slot} offers skills to train");
        }
        Event::SkillChoiceClosed => line!("{at} the skill choice closed"),
        Event::StableOpened { vid } => line!("{at} the stable of vid {vid} opened"),
        Event::StableClosed => line!("{at} the stable closed"),
        Event::StoreroomOpened { vid } => {
            line!("{at} the storeroom opened at the keeper vid {vid}");
        }
        Event::StoreroomClosed => line!("{at} the storeroom closed"),
        Event::UpgradeOffered { slot } => line!("{at} an upgrade of slot {slot} offered"),
        Event::UpgradeClosed => line!("{at} the upgrade offer closed"),
        Event::SocketsOffered { slot } => {
            line!("{at} a change of the sockets of slot {slot} offered");
        }
        Event::SocketsClosed => line!("{at} the offer to change sockets closed"),
        Event::BonusesOffered { slot, last } => {
            let after = match last {
                None => "",
                Some(true) => ", the last one worked",
                Some(false) => ", the last one failed",
            };
            line!("{at} a change of the bonuses of slot {slot} offered{after}");
        }
        Event::BonusesClosed => line!("{at} the offer to change bonuses closed"),
        Event::UpgradeDone { slot, worked } => {
            let how = if *worked { "worked" } else { "failed" };
            line!("{at} the upgrade of slot {slot} {how}")
        }
        Event::MountChanged { vid, look: 0 } => line!("{at} vid {vid} is on foot"),
        Event::MountChanged { vid, look } => line!("{at} vid {vid} rides a {look}"),
        Event::MountStateChanged => line!("{at} our mount changed"),
        Event::RunSpeedChanged { run_speed } => line!("{at} run speed {run_speed} cm/s"),
        Event::AffectsChanged => line!("{at} what our skills raise changed"),
        Event::CanBuild => line!("{at} we may build this world"),
        Event::Placeables => line!("{at} more of what we may place"),
        Event::Wearables => line!("{at} more of what worn items need"),
        Event::Placed { id } => line!("{at} placement {id} placed"),
        Event::Unplaced { id } => line!("{at} placement {id} taken out"),
        Event::Economy(of) => line!("{at} told of {of:?}"),
        Event::SkillGroupChanged { group } => line!("{at} skill group {group}"),
        Event::SkillChanged { skill, level, .. } => {
            line!("{at} skill {skill}: {}", skill_level_text(*level));
        }
        Event::Arrived(point) => line!("{at} arrived at ({}, {})", point.x, point.y),
        Event::MoveRefused(point) => {
            line!("{at} move refused: back at ({}, {})", point.x, point.y);
        }
        Event::Damaged { vid, amount, flags } => {
            line!("{at} vid {vid} took {amount} damage (flags {flags:#04x})");
        }
        Event::Died { vid } => line!("{at} vid {vid} died"),
        Event::Pushed { vid, thrown } => {
            let how = if *thrown { "thrown down" } else { "pushed" };
            line!("{at} vid {vid} {how}");
        }
        Event::Shot {
            shooter,
            target,
            at: aim,
        } => line!(
            "{at} vid {shooter} shot at vid {target} at ({}, {})",
            aim.x,
            aim.y
        ),
        Event::Flight { kind, from, to } => {
            line!("{at} {kind:?} flies from vid {from} to vid {to}");
        }
        Event::EntityEffect { kind, vid } => line!("{at} vid {vid} shows {kind:?}"),
        Event::Fishing { vid, step, float } => {
            line!(
                "{at} vid {vid} fishing {step:?}, float at ({}, {})",
                float.x,
                float.y
            );
        }
        Event::Chat(line) => line!(
            "{at} chat {:?}{}: {}",
            line.kind,
            if line.mine { " (mine)" } else { "" },
            shown(&line.text)
        ),
        // Never what was whispered: `play`'s lines go to the launcher's
        // game.log.
        Event::Whisper { name, line } => match line.kind {
            WhisperKind::Sent => line!("{at} whispered to {}", shown(name)),
            WhisperKind::Received => line!("{at} a whisper from {}", shown(name)),
            WhisperKind::Refused(_) | WhisperKind::Challenge => {}
        },
        Event::WhisperRefused { name, reason } => {
            let why = match reason {
                WhisperRefusal::NotOnline => "nobody of that name is in the game".to_owned(),
                WhisperRefusal::TooMany => "too many whispers".to_owned(),
                WhisperRefusal::Refused => "they take no whispers".to_owned(),
                WhisperRefusal::RefusedByUs => "we take no whispers ourselves".to_owned(),
                WhisperRefusal::Other(reason) => format!("reason {reason}"),
            };
            line!("{at} the whisper to {} did not go out: {why}", shown(name));
        }
        Event::Friends => line!("{at} friends listed"),
        Event::FriendChanged { name, change } => {
            line!("{at} friend {}: {change:?}", shown(name));
        }
        Event::FriendAsked { name } => line!("{at} {} asks to be our friend", shown(name)),
        Event::FriendNotice { name, notice } => {
            line!("{at} friend request, {}: {notice:?}", shown(name));
        }
        Event::GuildOffered { vid, level, gold } => {
            line!("{at} vid {vid} lets us found a guild: level {level}, {gold} gold");
        }
        Event::GuildJoined { name } => line!("{at} in the guild {}", shown(name)),
        Event::GuildMember { name, change } => {
            line!("{at} guild member {}: {change:?}", shown(name));
        }
        Event::GuildEnded { name, end } => {
            line!("{at} in the guild {} no more: {end:?}", shown(name));
        }
        Event::GuildAsked { name, guild } => {
            line!(
                "{at} {} invites us to the guild {}",
                shown(name),
                shown(guild)
            );
        }
        Event::GuildNotice { name, notice } => {
            line!("{at} guild, {}: {notice:?}", shown(name));
        }
        Event::PartyAsked { name, join: false } => {
            line!("{at} {} invites us to a party", shown(name));
        }
        Event::PartyAsked { name, join: true } => {
            line!("{at} {} asks to join our party", shown(name));
        }
        Event::PartyNotice { name, notice } => {
            line!("{at} party request, {}: {notice:?}", shown(name));
        }
        Event::PartyJoined { .. } => line!("{at} in a party"),
        Event::PartyMember { name, change } => {
            line!("{at} party member {}: {change:?}", shown(name));
        }
        Event::PartyEnded(why) => line!("{at} in no party any more: {why:?}"),
        Event::PartyShare(share) => line!("{at} the party shares experience: {share:?}"),
        Event::TradeAsked { name } => line!("{at} {} asks us to trade", shown(name)),
        Event::TradeNotice { name, notice } => {
            line!("{at} trade, {}: {notice:?}", shown(name));
        }
        Event::TradeOpened { name } => line!("{at} we trade with {}", shown(name)),
        Event::TradeChanged { .. } => line!("{at} the trade changed"),
        Event::TradeEnded { name, end } => {
            line!("{at} the trade with {} is over: {end:?}", shown(name));
        }
        Event::Emote { vid, emote, with } => match with {
            Some(other) => line!(
                "{at} {vid} does an emote with {other}: {}",
                emote_name(*emote)
            ),
            None => line!("{at} {vid} does an emote: {}", emote_name(*emote)),
        },
        Event::EmoteAsked { name, emote } => {
            line!(
                "{at} {} asks for an emote: {}",
                shown(name),
                emote_name(*emote)
            );
        }
        Event::EmoteNotice { name, notice } => {
            line!("{at} emote, {}: {notice:?}", shown(name));
        }
        Event::LoggedOut => line!("{at} logged out"),
        // Printed once at the end from `Session::error`.
        Event::Failed(_) => {}
        Event::Ignored { what, why } => tracing::debug!(what, why, "ignored"),
    }
}

/// Creates a capture file (and its folder).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_capture(path: &std::path::Path) -> Result<Capture> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    Capture::create(path).with_context(|| format!("creating {}", path.display()))
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        server: ServerArgs,
    }

    /// The server's settings from `args` over `config`.
    fn server(args: &[&str], config: &ClientConfig) -> Result<ServerArgs> {
        let mut cli = Cli::try_parse_from(std::iter::once("openm2").chain(args.iter().copied()))?;
        let config = cli.server.for_flags(config.clone());
        cli.server.apply(&config)?;
        Ok(cli.server)
    }

    #[test]
    fn flags_win_over_the_settings_file_which_wins_over_the_defaults() {
        let pin: KeyPin = "sha256:5e1f0a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7"
            .parse()
            .unwrap();
        let config = ClientConfig {
            host: Some("play.example.net".to_owned()),
            auth_port: Some(21002),
            server_key: Some(pin),
            sign_in_prompt: Some(m2_net::authorize::SignInPrompt::Login),
            ..ClientConfig::default()
        };
        let from_file = server(&[], &config).unwrap();
        assert_eq!(
            (
                from_file.host.as_str(),
                from_file.auth_port,
                from_file.game_port
            ),
            ("play.example.net", 21002, GAME_PORT)
        );
        assert_eq!(from_file.server_key, Some(pin));
        assert_eq!(
            from_file.net_config().sign_in_prompt,
            Some(m2_net::authorize::SignInPrompt::Login)
        );

        let flags = server(
            &[
                "--host",
                "127.0.0.1",
                "--auth-port",
                "1",
                "--game-port",
                "2",
            ],
            &config,
        )
        .unwrap();
        assert_eq!(
            (flags.host.as_str(), flags.auth_port, flags.game_port),
            ("127.0.0.1", 1, 2)
        );

        // Another server than the file's takes nothing of the file's server:
        // not its ports, not its key (a local save the launcher runs).
        let other = server(&["--host", "127.0.0.1"], &config).unwrap();
        assert_eq!(
            (other.host.as_str(), other.auth_port, other.game_port),
            ("127.0.0.1", AUTH_PORT, GAME_PORT)
        );
        assert_eq!(other.server_key, None);
        assert_eq!(
            other.net_config().sign_in_prompt,
            Some(m2_net::authorize::SignInPrompt::Login),
            "what the provider shows is the player's, for every server"
        );
        // The file's own server, by its host in any case, takes it all.
        let same = server(&["--host", "PLAY.example.net"], &config).unwrap();
        assert_eq!((same.auth_port, same.server_key), (21002, Some(pin)));

        let defaults = server(&["--host", "127.0.0.1"], &ClientConfig::default()).unwrap();
        assert_eq!(
            (defaults.auth_port, defaults.game_port),
            (AUTH_PORT, GAME_PORT)
        );
        assert_eq!(defaults.net_config().sign_in_prompt, None);
    }

    #[test]
    fn without_a_host_anywhere_the_server_is_asked_for() {
        let error = server(&[], &ClientConfig::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("--host"), "{error}");
        // `play`'s list needs none: the rest is filled in all the same.
        let mut cli = Cli::try_parse_from(["openm2", "--auth-port", "5"]).unwrap();
        cli.server.fill(&ClientConfig::default());
        assert_eq!(
            (
                cli.server.host.as_str(),
                cli.server.auth_port,
                cli.server.game_port
            ),
            ("", 5, GAME_PORT)
        );
        let address = server(&["--host", "a.example"], &ClientConfig::default())
            .unwrap()
            .address()
            .unwrap();
        assert_eq!(address.place(), "a.example");
    }
}
