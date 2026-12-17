//! `openm2 content import`: openm2's own content format from the operator's
//! own client, through `m2_import::content`: its maps and their walk masks,
//! monsters, items, skills, the player races' run speeds, and the spawn
//! lists its map folders carry. The files go to the operator's folder and
//! never into the repo (`docs/source-policy.md`); each starts with
//! [`m2_content::IMPORT_MARKER`]. The operator writes the packs the spawn
//! lists' groups name, and the rest of the spawns.
//!
//! `content.toml` carries the import's number ([`IMPORT`]): `content
//! current` tells a launcher whether to import again.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use clap::{Args, Subcommand};
use m2_content::{IMPORT_MARKER, IMPORTED_SPAWNS, Pack, SPAWNS_DIR, parse_packs};
pub use m2_import::content::IMPORT;
use m2_import::content::{Imported, files, import as import_content};

use crate::files::{KeysArg, open_vfs};

/// `content` subcommands.
#[derive(Debug, Subcommand)]
pub enum ContentCommand {
    /// Write openm2's content files (maps and their walk masks, monsters,
    /// items, skills, run speeds, the spawns its maps carry) from your own
    /// client into a folder of yours; never commit them
    Import(ImportArgs),
    /// Whether a content folder holds this openm2's import: exit code 0 when
    /// it does; 1, saying why not, when importing again would write
    /// something else
    Current {
        /// The content folder
        dir: PathBuf,
    },
}

/// `content import`'s arguments.
#[derive(Debug, Args)]
pub struct ImportArgs {
    /// The client folder
    #[arg(long, value_name = "DIR")]
    client: PathBuf,
    #[command(flatten)]
    keys: KeysArg,
    /// The content folder to write (for example local/content)
    #[arg(long, value_name = "DIR")]
    out: PathBuf,
    /// The content's name in content.toml
    #[arg(long, default_value = "imported")]
    name: String,
    /// Replace files an earlier import wrote (spawns/imported.toml too;
    /// the other spawn files and packs.toml are never touched)
    #[arg(long)]
    force: bool,
}

/// Runs a `content` command.
pub fn content(command: ContentCommand) -> Result<ExitCode> {
    match command {
        ContentCommand::Import(args) => import(&args),
        ContentCommand::Current { dir } => current(&dir),
    }
}

/// `content current`: whether the folder at `dir` holds this openm2's
/// import, as a launcher asks before it hosts a save (`docs/specs/update.md`).
/// One line says so, or why not.
fn current(dir: &Path) -> Result<ExitCode> {
    let path = dir.join("content.toml");
    let current = match std::fs::read_to_string(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            m2_import::content::current(None)
        }
        Err(error) => Err(format!("it doesn't read: {error}")),
        Ok(text) => m2_import::content::current(Some(&text)),
    };
    match current {
        Ok(()) => {
            println!("this openm2's import ({IMPORT})");
            Ok(ExitCode::SUCCESS)
        }
        Err(why) => {
            println!("{why}");
            Ok(ExitCode::FAILURE)
        }
    }
}

fn import(args: &ImportArgs) -> Result<ExitCode> {
    let keys = args.keys.load()?;
    let vfs = open_vfs(&args.client, &keys)?;
    let client = m2_import::Client {
        files: &m2_assets::client::Disk,
        folder: &args.client,
        vfs: &vfs,
        keys: &keys,
    };
    let Imported {
        content,
        summary,
        notes,
        warnings,
    } = import_content(client, &args.name, read_packs(&args.out)?)?;
    for warning in warnings {
        eprintln!("{warning}");
    }
    write(&files(&content)?, &args.out, args.force)?;
    println!("wrote {}: {summary}", args.out.display());
    for note in notes {
        println!("{note}");
    }
    println!(
        "next: write packs.toml (then import again) and spawns/*.toml in that folder (docs/server.md, \"Content\")"
    );
    Ok(ExitCode::SUCCESS)
}

/// The operator's `packs.toml` in the content folder, if there is one: the
/// spawn lists' groups name its packs.
fn read_packs(out: &Path) -> Result<Vec<Pack>> {
    let path = out.join("packs.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    parse_packs(&text).map_err(|errors| {
        anyhow::anyhow!("{} breaks the format's rules:\n{errors}", path.display())
    })
}

/// Writes the imported `files` ([`files`]) into `out`, refusing to replace
/// any without `force`; the operator's files (`packs.toml`, the other spawn
/// files, …) are never touched. An earlier import's spawns go when this
/// client has none.
fn write(files: &[(String, Vec<u8>)], out: &Path, force: bool) -> Result<()> {
    let imported_spawns = format!("{SPAWNS_DIR}/{IMPORTED_SPAWNS}.toml");
    if !force {
        for (path, _) in files {
            let target = out.join(path);
            if target.exists() {
                bail!(
                    "{} exists: an earlier import? --force replaces the imported files (packs.toml and the other spawn files are never touched)",
                    target.display()
                );
            }
        }
    }
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    if !files.iter().any(|(path, _)| *path == imported_spawns) {
        // An earlier import's spawns, when this client has none (any
        // import's marker, whichever words it had then).
        let stale = out.join(&imported_spawns);
        let mark = IMPORT_MARKER.split(':').next().unwrap_or(IMPORT_MARKER);
        if std::fs::read_to_string(&stale).is_ok_and(|text| text.starts_with(mark)) {
            std::fs::remove_file(&stale)
                .with_context(|| format!("removing {}", stale.display()))?;
        }
    }
    for (path, bytes) in files {
        let target = out.join(path);
        if let Some(folder) = target.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("creating {}", folder.display()))?;
        }
        std::fs::write(&target, bytes).with_context(|| format!("writing {}", target.display()))?;
    }
    Ok(())
}
