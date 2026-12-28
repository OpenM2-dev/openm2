//! `openm2 agent` without the game's files, as an MCP client talks to it:
//! it plays on openm2's own server, in this process on 127.0.0.1, with
//! made-up content. What needs the windows is tested in `m2-client`, and by
//! hand on an import of a player's client (`docs/specs/agent.md`).

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{IpAddr, Ipv4Addr};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use m2_net::DeviceKey;
use m2_server::store::{Store, key_account_name};
use m2_server::{Running, ServerConfig, start};
use serde_json::{Value, json};

/// How long a reply may take.
const PATIENCE: Duration = Duration::from_secs(60);

/// A map, two foes 2 m apart south of where Shinsoo's characters start, a
/// shop's keeper, and a start with gold, a sword and potions.
fn content() -> m2_content::Content {
    let mut sources = m2_content::Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"agent\"\n"),
        (
            "maps.toml",
            "format = 1\n[[map]]\nname = \"m\"\nbase = [9600, 2700]\nsize = [256, 256]\n",
        ),
        (
            "monsters.toml",
            "format = 1\n[[monster]]\nvnum = 1001\nname = \"Foe\"\nkind = \"monster\"\nrun_speed = 4\n\
             hp = 40\nexperience = 50\nattack_range = 1.5\ngold = [20, 20]\n\
             [[monster]]\nvnum = 1002\nname = \"Keeper\"\nkind = \"npc\"\nmoves = false\n",
        ),
        (
            "spawns/a.toml",
            "format = 1\n[[group]]\nmap = \"m\"\nat = [34, 84]\nradius = 1\ncount = 2\nmonster = 1001\nrespawn = 600\n\
             [[npc]]\nmap = \"m\"\nat = [35, 82]\nmonster = 1002\n",
        ),
        (
            "items.toml",
            "format = 1\n[[item]]\nvnum = 3001\nname = \"Sword\"\nkind = 1\nsize = 2\nwear_flags = 16\n\
             values = [0, 0, 0, 10, 12, 0]\n\
             [[item]]\nvnum = 3004\nname = \"Potion\"\nkind = 3\nflags = 4\nvalues = [100, 0, 0, 0, 0, 0]\nsell_price = 3\n",
        ),
        (
            "start.toml",
            "format = 1\nlevel = 5\ngold = 100\n[[item]]\nitem = 3001\n[[item]]\nitem = 3004\ncount = 5\n",
        ),
        (
            "shops.toml",
            "format = 1\n[[good]]\nnpc = 1002\nitem = 3004\ncount = 10\nprice = 40\n",
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    m2_content::parse(&sources).unwrap()
}

/// The agent's program, and the client's end of its pipes.
struct Agent {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    asked: u64,
}

impl Agent {
    fn start(server: &Running, key: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_openm2"))
            .args([
                "agent",
                "--auth-port",
                &server.auth_port().to_string(),
                "--game-port",
                &server.game_port().to_string(),
                "--server-key",
                &server.server_key().to_string(),
                "--device-key",
            ])
            .arg(key)
            .env_remove("RUST_LOG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout: ChildStdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                // Nothing but the protocol's messages goes to stdout.
                if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    break;
                }
            }
        });
        Self {
            stdin: child.stdin.take(),
            child,
            lines,
            asked: 0,
        }
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
    }

    /// Calls a tool; its request's id.
    fn call(&mut self, tool: &str, input: Value) -> u64 {
        self.asked += 1;
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": self.asked,
            "method": "tools/call",
            "params": {"name": tool, "arguments": input},
        }));
        self.asked
    }

    /// The next reply, to `id`: its text, as an error if the tool says it
    /// is one.
    fn reply(&mut self, id: u64) -> Result<String, String> {
        let reply = self.lines.recv_timeout(PATIENCE).unwrap();
        assert_eq!(reply["id"], id, "{reply}");
        let result = &reply["result"];
        let text = result["content"][0]["text"].as_str().unwrap().to_owned();
        if result["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }

    fn ask(&mut self, tool: &str, input: Value) -> Result<String, String> {
        let id = self.call(tool, input);
        self.reply(id)
    }

    fn steps(&mut self, steps: &[&str]) -> Result<String, String> {
        self.ask("do", json!({ "steps": steps }))
    }

    /// Takes a call back.
    fn cancel(&mut self, id: u64) {
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": {"requestId": id},
        }));
    }

    /// Where the character stands, in the state's words.
    fn place(&mut self) -> String {
        let state = self.ask("look", json!({})).unwrap();
        let (_, place) = state.split_once(" at ").unwrap();
        place.split_whitespace().next().unwrap().to_owned()
    }

    /// Closes its stdin, as a client that goes does; how it ends.
    fn close(mut self) -> ExitStatus {
        self.stdin = None;
        let since = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(since.elapsed() < PATIENCE, "it does not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn has(text: &str, words: &[&str]) {
    for words in words {
        assert!(text.contains(words), "missing {words:?} in\n{text}");
    }
}

/// One game from start to end: the state in words, a sword worn, a foe
/// fought until it is dead, its gold picked up, a purchase and a sale, what
/// can't be done, a cancelled wait, a second game, and the program gone
/// with its client.
#[test]
fn an_agent_plays_on_our_own_server_without_the_games_files() {
    let folder = std::env::temp_dir().join(format!("openm2-agent-test-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let key = folder.join("device-key.pem");
    let account = key_account_name(&DeviceKey::load_or_create(&key).unwrap().public_key());
    let runtime = m2_server::runtime().unwrap();
    let server = runtime
        .block_on(start(
            ServerConfig {
                listen: IpAddr::V4(Ipv4Addr::LOCALHOST),
                auth_port: 0,
                game_port: 0,
                core: m2_server_core::Config {
                    key_sign_in: true,
                    game_masters: [account].into(),
                    ..m2_server_core::Config::default()
                },
                content: std::sync::Arc::new(content()),
                ..ServerConfig::default()
            },
            Store::memory(),
        ))
        .unwrap();
    let mut agent = Agent::start(&server, &key);

    let none = agent.ask("look", json!({})).unwrap_err();
    has(&none, &["no game is running: call `start` first"]);

    let state = agent
        .ask("start", json!({"name": "Ann", "empire": "jinno"}))
        .unwrap();
    has(
        &state,
        &[
            "screen game",
            "\"Ann\" lv 5",
            "gold 100",
            "near (metres east,south of you)",
            "monster 1001",
            "npc \"Keeper\"",
            "bag: 2 of 90 slots",
        ],
    );
    let bag = agent.ask("look", json!({"at": "bag"})).unwrap();
    has(&bag, &["0 Item 3001", "Item 3004 x5"]);

    // Only what changed is told: the sword, worn.
    let worn = agent.steps(&["use 0"]).unwrap();
    has(&worn, &["done", "worn: 94 Item 3001", "slot 0 is empty"]);
    assert!(!worn.contains("Keeper"), "{worn}");

    let fought = agent
        .steps(&["say /level 30", "attack nearest", "pickup nearest"])
        .unwrap();
    has(&fought, &["done, all 3", "lv 30", "died", "gold 120"]);

    let shopped = agent
        .steps(&["talk nearest", "buy 0", "wait 0.3", "sell 1"])
        .unwrap();
    has(
        &shopped,
        &["done, all 4", "the shop sells: 0 Item 3004 x10 for 40 gold"],
    );
    let state = agent.ask("look", json!({})).unwrap();
    has(&state, &["the open shop sells: 0 Item 3004 x10"]);

    // What fails says which step and why; what is no step runs none.
    let wrong = agent
        .steps(&["walk 2,0", "use 80", "walk 2,0"])
        .unwrap_err();
    has(&wrong, &["step 2 of 3 (`use 80`) failed: slot 80 is empty"]);
    let skill = agent.steps(&["skill 1", "walk 2,0"]).unwrap_err();
    has(&skill, &["(`skill 1`) failed: skill 1 is not learned"]);
    let window = agent.steps(&["click menu.settings"]).unwrap_err();
    has(&window, &["there are no windows"]);
    let none = agent.steps(&["walk 2,0", "fly"]).unwrap_err();
    has(&none, &["`fly` is no step"]);

    // A step taken back ends at once; what comes after goes on.
    let waiting = agent.call("do", json!({"steps": ["wait 60"]}));
    agent.cancel(waiting);
    assert_eq!(agent.reply(waiting), Err("cancelled".to_owned()));

    // Of two calls sent together only the one taken back is: the steps
    // under way go on.
    let going = agent.call("do", json!({"steps": ["wait 1", "say still here"]}));
    let waiting = agent.call("look", json!({}));
    agent.cancel(waiting);
    assert_eq!(agent.reply(waiting), Err("cancelled".to_owned()));
    has(&agent.reply(going).unwrap(), &["done, all 2", "still here"]);

    // A walk taken back ends where the character is, not where it went.
    let from = agent.place();
    let walking = agent.call("do", json!({"steps": ["walk 40,0"]}));
    std::thread::sleep(Duration::from_millis(1_500));
    agent.cancel(walking);
    assert_eq!(agent.reply(walking), Err("cancelled".to_owned()));
    std::thread::sleep(Duration::from_millis(300));
    let stopped = agent.place();
    assert_ne!(stopped, from);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(agent.place(), stopped);

    // Another game ends this one; the server knows the character.
    let again = agent
        .ask("start", json!({"name": "Ann", "empire": "jinno"}))
        .unwrap();
    has(&again, &["screen game", "\"Ann\" lv 30"]);
    assert_eq!(
        agent.ask("stop", json!({})),
        Ok("the game ended".to_owned())
    );
    let none = agent.ask("look", json!({})).unwrap_err();
    has(&none, &["no game is running"]);

    // A start is taken back like any call.
    let starting = agent.call("start", json!({"name": "Ann", "empire": "jinno"}));
    agent.cancel(starting);
    let why = agent.reply(starting).unwrap_err();
    has(&why, &["the game did not begin: cancelled"]);

    // The client goes in the middle of a game.
    agent.ask("start", json!({"name": "Ann"})).unwrap();
    agent.call("do", json!({"steps": ["wait 60"]}));
    let began = Instant::now();
    assert!(agent.close().success());
    assert!(began.elapsed() < Duration::from_secs(20));
    runtime.block_on(server.stop());
    std::fs::remove_dir_all(&folder).unwrap();
}
