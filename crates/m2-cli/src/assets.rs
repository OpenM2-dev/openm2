//! `openm2 assets import`, `openm2 assets check` and `openm2 assets current`
//! (`docs/specs/assets.md`): the player's own client converted into an
//! asset folder of openm2's own formats, on the player's machine (the
//! import itself is `m2_import`'s), a whole folder read back, and whether a
//! folder holds this openm2's import.
//!
//! The import writes nowhere but `--out`, on one thread for each of the
//! machine's processors (`--threads`), the same files however many. Never
//! commit what it writes (`docs/source-policy.md`). A hidden `--relayed`
//! hands its heavy work to helpers as a page's workers get it, for tests.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;
use std::task::{Context, Poll, Waker};

use anyhow::{Context as _, Result, bail};
use clap::{Args, Subcommand};
use m2_assets::actor_file::{ACTOR_SUFFIX, ActorFile, MOTION_SUFFIX, MotionFile};
use m2_assets::client::Disk;
use m2_assets::effect_file::{EFFECT_SUFFIX, EffectFile};
use m2_assets::fly_file::{FLY_SUFFIX, FlyFile};
use m2_assets::folder::{AssetFolder, FOLDER_FILE, FolderFile, FolderSink, resolve};
use m2_assets::items_file::ItemsFile;
use m2_assets::map_file::{AREA_FILE, AreaFile, MAP_FILE};
use m2_assets::skills_file::SkillsFile;
use m2_assets::skin_file::{ImageRef, SkinFile};
use m2_client::map_folder::AssetMap;
use m2_client::parts::name_bytes;
use m2_formats::gltf::Gltf;
use m2_import::work::{Done, Helpers, Job, Kept, Waiting, answer, decode_answers, encode_jobs};
use m2_import::{Client, IMPORT, Options, Step, parallel, threads};

use crate::files::{KeysArg, open_vfs};

/// `assets` subcommands.
#[derive(Debug, Subcommand)]
pub enum AssetsCommand {
    /// Convert your own client's actors (their models, animations,
    /// textures, motions and sounds) and maps (terrain, water, buildings,
    /// trees, sky) into an asset folder of yours, in openm2's own formats;
    /// never commit it
    Import(ImportArgs),
    /// Read a whole asset folder back: every file, and every file they name
    Check {
        /// The asset folder
        dir: PathBuf,
    },
    /// Whether an asset folder holds this openm2's import: exit code 0 when
    /// it does; 1, saying why not, when importing again would write
    /// something else
    Current {
        /// The asset folder
        dir: PathBuf,
    },
}

/// `assets import`'s arguments.
#[derive(Debug, Args)]
pub struct ImportArgs {
    /// The client folder
    #[arg(long, value_name = "DIR")]
    client: PathBuf,
    #[command(flatten)]
    keys: KeysArg,
    /// The asset folder to write (for example local/assets)
    #[arg(long, value_name = "DIR")]
    out: PathBuf,
    /// Only this model script (a game path, `warrior_m.msm`), with what it
    /// uses (repeatable); without it, --map and --effect, every player race's and
    /// every monster's of the monster list, every map, and what `play`
    /// needs: the interface, items, skills, music
    #[arg(long = "actor", value_name = "PATH")]
    actors: Vec<String>,
    /// Only this map (its folder, as `map ls` lists them), with what it
    /// uses (repeatable); without it, --actor and --effect, every map and actor
    #[arg(long = "map", value_name = "FOLDER")]
    maps: Vec<String>,
    /// Only this effect script (a game path, `.mse`, or a flying effect's,
    /// `.msf`), with what it uses
    /// (repeatable); the actors and maps import those they name
    #[arg(long = "effect", value_name = "PATH")]
    effects: Vec<String>,
    /// The folder's name in assets.toml
    #[arg(long, default_value = "imported")]
    name: String,
    /// Replace the files an earlier import wrote
    #[arg(long)]
    force: bool,
    /// Threads to read and convert on (default: one for each of the
    /// machine's processors); the files are the same however many
    #[arg(long, value_name = "N")]
    threads: Option<NonZeroUsize>,
    /// Hands the models, textures and areas to N helpers that get them as
    /// bytes, keep their own models and answer later, as a page's workers
    /// do: slower; for tests
    #[arg(long, value_name = "N", hide = true)]
    relayed: Option<NonZeroUsize>,
}

/// Runs an `assets` command.
pub fn assets(command: AssetsCommand) -> Result<ExitCode> {
    match command {
        AssetsCommand::Import(args) => import(&args),
        AssetsCommand::Check { dir } => check(&dir),
        AssetsCommand::Current { dir } => current(&dir),
    }
}

fn import(args: &ImportArgs) -> Result<ExitCode> {
    let keys = args.keys.load()?;
    let vfs = open_vfs(&args.client, &keys)?;
    if !args.force && std::fs::read_dir(&args.out).is_ok_and(|mut entries| entries.next().is_some())
    {
        bail!(
            "{} is not empty: an earlier import? --force replaces the files an import writes",
            args.out.display()
        );
    }
    std::fs::create_dir_all(&args.out)
        .with_context(|| format!("creating {}", args.out.display()))?;
    let options = Options {
        actors: args
            .actors
            .iter()
            .filter_map(|a| name_bytes(a).ok())
            .collect(),
        maps: args
            .maps
            .iter()
            .map(|m| name_bytes(m))
            .collect::<Result<_>>()?,
        effects: args
            .effects
            .iter()
            .map(|e| name_bytes(e))
            .collect::<Result<_>>()?,
        name: args.name.clone(),
        threads: threads(args.threads),
    };
    let client = Client {
        files: &Disk,
        folder: &args.client,
        vfs: &vfs,
        keys: &keys,
    };
    let out = FolderSink {
        root: args.out.clone(),
        replace: args.force,
    };
    let mut run = match args.relayed {
        Some(helpers) => m2_import::start_with(
            client,
            &out,
            options,
            Box::new(Relayed::new(&vfs, &out, helpers.get())),
        )?,
        None => m2_import::start(client, &out, options)?,
    };
    let summary = loop {
        let step = block_on(run.next());
        for line in run.said() {
            eprintln!("{line}");
        }
        if let Step::Done(summary) = step? {
            break summary;
        }
    };
    for line in summary.lines(&args.out.display().to_string()) {
        println!("{line}");
    }
    Ok(ExitCode::SUCCESS)
}

/// Runs a future on this thread until it is ready; the import's futures
/// wait for nothing but helpers that answer at a later asking.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

/// Helpers that get their jobs as bytes, each keeping its own models, and
/// answer at the second asking, as a page's workers do (`--relayed`).
struct Relayed<'a> {
    vfs: &'a m2_assets::Vfs,
    out: &'a dyn m2_assets::AssetSink,
    kept: Vec<Kept>,
    /// Which helper read each GR2 file not yet written.
    models: RefCell<HashMap<Vec<u8>, usize>>,
    /// The helper the next job goes to.
    next: Cell<usize>,
}

impl<'a> Relayed<'a> {
    fn new(vfs: &'a m2_assets::Vfs, out: &'a dyn m2_assets::AssetSink, helpers: usize) -> Self {
        Self {
            vfs,
            out,
            kept: (0..helpers.max(1)).map(|_| Kept::default()).collect(),
            models: RefCell::new(HashMap::new()),
            next: Cell::new(0),
        }
    }

    /// The helper `job` goes to: in turn, but a model's writing where it
    /// was read.
    fn helper_for(&self, job: &Job) -> Result<usize> {
        if let Job::WriteModel { gr2, .. } = job {
            return self
                .models
                .borrow_mut()
                .remove(gr2)
                .with_context(|| format!("{} was never read", gr2.escape_ascii()));
        }
        let helper = self.next.get();
        self.next.set((helper + 1) % self.kept.len());
        if let Some(gr2) = job.model() {
            self.models.borrow_mut().insert(gr2.to_vec(), helper);
        }
        Ok(helper)
    }
}

impl Helpers for Relayed<'_> {
    fn run<'h>(&'h self, jobs: Vec<Job>) -> Waiting<'h> {
        Box::pin(async move {
            Later(false).await;
            let count = jobs.len();
            let mut dealt: Vec<Vec<(usize, Job)>> = self.kept.iter().map(|_| Vec::new()).collect();
            for (index, job) in jobs.into_iter().enumerate() {
                let helper = self.helper_for(&job)?;
                if let Some(jobs) = dealt.get_mut(helper) {
                    jobs.push((index, job));
                }
            }
            let mut done: Vec<Option<Done>> = (0..count).map(|_| None).collect();
            for (jobs, kept) in dealt.iter().zip(&self.kept) {
                let bytes = encode_jobs(jobs.iter().map(|(_, job)| job));
                let answers = decode_answers(&answer(self.vfs, kept, &bytes)?)?;
                for ((index, _), answer) in jobs.iter().zip(answers) {
                    for (path, bytes) in &answer.files {
                        self.out.write(path, bytes)?;
                    }
                    if let Some(slot) = done.get_mut(*index) {
                        *slot = Some(answer.done);
                    }
                }
            }
            done.into_iter()
                .map(|done| done.context("a job went unanswered"))
                .collect()
        })
    }
}

/// Ready at the second asking.
struct Later(bool);

impl Future for Later {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        context.waker().wake_by_ref();
        Poll::Pending
    }
}

/// What `assets check` counted.
#[derive(Default)]
struct Checked {
    files: BTreeMap<&'static str, usize>,
    problems: Vec<String>,
    /// The sizes of the images regions name, read once (`None`: unreadable).
    sizes: BTreeMap<String, Option<(u32, u32)>>,
    /// The music `assets.toml` names, read as music: streamed, however
    /// long.
    music: BTreeSet<String>,
}

impl Checked {
    fn problem(&mut self, path: &str, what: impl std::fmt::Display) {
        self.problems.push(format!("{path}: {what}"));
    }

    /// A reference of `file` that must name a file of the folder.
    fn reference(&mut self, folder: &AssetFolder, file: &str, kind: &str, reference: &str) {
        match resolve(file, reference) {
            Ok(path) if folder.exists(&path) => {}
            Ok(path) => self.problem(file, format!("its {kind} {path} isn't in the folder")),
            Err(error) => self.problem(file, error),
        }
    }

    /// An image `file` names (`docs/specs/assets.md`, "Images"): its PNG
    /// must be in the folder, and a region inside it.
    fn image(&mut self, folder: &AssetFolder, file: &str, what: &str, image: &str) {
        let image = match ImageRef::resolve(file, image) {
            Ok(image) => image,
            Err(error) => return self.problem(file, format!("{what}: {error}")),
        };
        if !folder.exists(&image.file) {
            return self.problem(file, format!("{what}: {} isn't in the folder", image.file));
        }
        let Some([x, y, width, height]) = image.region else {
            return;
        };
        let size = *self.sizes.entry(image.file.clone()).or_insert_with(|| {
            let bytes = folder.read(&image.file).ok()?;
            let (picture, _) = m2_render::png::decode_any(&bytes).ok()?;
            Some((picture.width(), picture.height()))
        });
        if let Some((w, h)) = size
            && (u64::from(x) + u64::from(width) > u64::from(w)
                || u64::from(y) + u64::from(height) > u64::from(h))
        {
            self.problem(
                file,
                format!(
                    "{what}: its region goes past the {w}×{h} image {}",
                    image.file
                ),
            );
        }
    }

    /// A file `assets.toml` names, read and checked by `parse`, which gives
    /// its images and its other files; counted as `kind`.
    fn table(
        &mut self,
        folder: &AssetFolder,
        kind: &'static str,
        reference: &str,
        parse: impl Fn(&str) -> Result<(Vec<(String, String)>, Vec<(String, String)>), String>,
    ) -> Option<String> {
        let path = match resolve(FOLDER_FILE, reference) {
            Ok(path) => path,
            Err(error) => {
                self.problem(FOLDER_FILE, error);
                return None;
            }
        };
        *self.files.entry(kind).or_default() += 1;
        let read = folder
            .read_text(&path)
            .map_err(|error| error.to_string())
            .and_then(|text| parse(&text));
        match read {
            Ok((images, files)) => {
                for (what, image) in &images {
                    self.image(folder, &path, what, image);
                }
                for (what, file) in &files {
                    self.reference(folder, &path, what, file);
                }
            }
            Err(error) => self.problem(&path, error),
        }
        Some(path)
    }
}

/// The images and other files of a skin, item or skills file, as text.
type Named = (Vec<(String, String)>, Vec<(String, String)>);

fn skin_named(text: &str) -> Result<Named, String> {
    let file = SkinFile::parse(text)?;
    let images = file
        .references()
        .into_iter()
        .map(|(what, image)| (what, image.to_owned()))
        .collect();
    Ok((images, Vec::new()))
}

fn items_named(text: &str) -> Result<Named, String> {
    let file = ItemsFile::parse(text)?;
    let (mut images, mut files) = (Vec::new(), Vec::new());
    for (what, reference) in file.references() {
        if what.ends_with("icon") {
            images.push((what, reference.to_owned()));
        } else {
            files.push((what, reference.to_owned()));
        }
    }
    Ok((images, files))
}

fn skills_named(text: &str) -> Result<Named, String> {
    let file = SkillsFile::parse(text)?;
    let images = file
        .references()
        .into_iter()
        .map(|(what, image)| (what, image.to_owned()))
        .collect();
    let looks = file
        .look_files()
        .into_iter()
        .map(|(what, effect)| (what, effect.to_owned()))
        .collect();
    Ok((images, looks))
}

/// `assets current`: whether the folder at `dir` holds this openm2's
/// import, as a launcher asks before it plays (`docs/specs/update.md`).
/// One line says so, or why not.
fn current(dir: &Path) -> Result<ExitCode> {
    let read = dir
        .join(FOLDER_FILE)
        .is_file()
        .then(|| FolderFile::read(&AssetFolder::new(dir)));
    match m2_import::current(read) {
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

fn check(dir: &Path) -> Result<ExitCode> {
    let folder = AssetFolder::new(dir);
    let mut checked = Checked::default();
    // The files assets.toml names for `play`, checked with it.
    let mut tables = BTreeSet::new();
    match FolderFile::read(&folder) {
        Ok(file) => {
            let actors = file
                .players
                .iter()
                .map(|p| &p.actor)
                .chain(file.monsters.iter().filter_map(|m| m.actor.as_ref()));
            for actor in actors {
                checked.reference(&folder, FOLDER_FILE, "actor", actor);
            }
            for map in &file.maps {
                checked.reference(&folder, FOLDER_FILE, "map", &map.map);
            }
            let named = [
                ("skins", file.skin.as_ref(), skin_named as fn(&str) -> _),
                ("item tables", file.items.as_ref(), items_named),
                ("skills files", file.skills.as_ref(), skills_named),
            ];
            for (kind, reference, parse) in named {
                if let Some(reference) = reference {
                    tables.extend(checked.table(&folder, kind, reference, parse));
                }
            }
            let music = file
                .music
                .iter()
                .flat_map(|m| [&m.login, &m.select, &m.game]);
            for sound in music.flatten() {
                checked.reference(&folder, FOLDER_FILE, "music", sound);
                checked.music.extend(resolve(FOLDER_FILE, sound).ok());
            }
            for sound in &file.hit_sounds {
                checked.reference(&folder, FOLDER_FILE, "hit sound", sound);
            }
            if let Some(sound) = &file.potion_sound {
                checked.reference(&folder, FOLDER_FILE, "potion sound", sound);
            }
            for sound in file.sounds.iter().flat_map(|s| s.files()) {
                checked.reference(&folder, FOLDER_FILE, "interface sound", sound);
            }
            for emote in &file.emotes {
                checked.image(&folder, FOLDER_FILE, "emote's picture", &emote.icon);
            }
            let shine = file.shine.iter().flat_map(|s| [&s.armour, &s.weapon]);
            for map in shine.flatten() {
                checked.reference(&folder, FOLDER_FILE, "shine map", map);
            }
            let effects = file.effects.iter().flat_map(|e| e.files());
            for effect in effects {
                checked.reference(&folder, FOLDER_FILE, "effect", effect);
            }
            for fly in file.flies.iter().flat_map(|f| f.files()) {
                checked.reference(&folder, FOLDER_FILE, "flying effect", fly);
            }
            if let Some(number) = &file.numbers {
                for effect in number.effects() {
                    checked.reference(&folder, FOLDER_FILE, "damage number", effect);
                }
                for image in number.images() {
                    checked.reference(&folder, FOLDER_FILE, "damage number's picture", image);
                }
            }
        }
        Err(error) => checked.problem(FOLDER_FILE, error),
    }
    let (files, refused) = folder.files()?;
    for path in &refused {
        checked.problem(
            &path.display().to_string(),
            "not a path an asset folder may have",
        );
    }
    // Every file on the threads, counted and reported in the files' order.
    let mut work = Vec::new();
    for path in &files {
        if tables.contains(path) {
            continue;
        }
        let lower = path.to_ascii_lowercase();
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        let kind = if lower.ends_with(ACTOR_SUFFIX) {
            "actors"
        } else if name == MAP_FILE {
            "maps"
        } else if name == AREA_FILE {
            "area files"
        } else if lower.ends_with(MOTION_SUFFIX) {
            "motions"
        } else if lower.ends_with(EFFECT_SUFFIX) {
            "effects"
        } else if lower.ends_with(FLY_SUFFIX) {
            "flying effects"
        } else if lower.ends_with(".glb") {
            "glTF files"
        } else if lower.ends_with(".png") {
            "PNG images"
        } else if lower.ends_with(".wav") || lower.ends_with(".mp3") {
            "sounds"
        } else {
            "other files"
        };
        *checked.files.entry(kind).or_default() += 1;
        work.push((path, kind));
    }
    let music = std::mem::take(&mut checked.music);
    let parts = parallel(threads(None), work, |(path, kind)| {
        let mut part = Checked::default();
        if let Err(error) = check_file(&folder, path, kind, &music, &mut part) {
            part.problem(path, format!("{error:#}"));
        }
        part
    });
    for part in parts {
        for (kind, count) in part.files {
            *checked.files.entry(kind).or_default() += count;
        }
        checked.problems.extend(part.problems);
    }
    for (kind, count) in &checked.files {
        println!("{count} {kind}");
    }
    if checked.problems.is_empty() {
        println!("every file reads, and every file they name is there");
        return Ok(ExitCode::SUCCESS);
    }
    println!("{} problems:", checked.problems.len());
    for problem in checked.problems.iter().take(50) {
        println!("  - {problem}");
    }
    if checked.problems.len() > 50 {
        println!("  - and {} more", checked.problems.len() - 50);
    }
    Ok(ExitCode::FAILURE)
}

/// Reads one file of an asset folder by its kind, and checks what it
/// names; `music` is what `assets.toml` names as music.
fn check_file(
    folder: &AssetFolder,
    path: &str,
    kind: &str,
    music: &BTreeSet<String>,
    checked: &mut Checked,
) -> Result<()> {
    match kind {
        "actors" => {
            let actor = ActorFile::parse(&folder.read_text(path)?).map_err(anyhow::Error::msg)?;
            for (what, reference) in actor.references() {
                checked.reference(folder, path, what, reference);
            }
        }
        "motions" => {
            let motion = MotionFile::parse(&folder.read_text(path)?).map_err(anyhow::Error::msg)?;
            for (what, reference) in motion.references() {
                checked.reference(folder, path, what, reference);
            }
        }
        "effects" => {
            // Every file it names, and its mesh effects as `play` reads them.
            let effect = EffectFile::parse(&folder.read_text(path)?).map_err(anyhow::Error::msg)?;
            for (what, reference) in effect.references() {
                checked.reference(folder, path, what, reference);
                if what == "mesh effect"
                    && let Ok(glb) = resolve(path, reference)
                    && folder.exists(&glb)
                {
                    let read = folder
                        .read(&glb)
                        .map_err(anyhow::Error::from)
                        .and_then(|bytes| Ok(Gltf::parse(&bytes)?.mesh_effect()?));
                    if let Err(error) = read {
                        checked.problem(path, format!("its mesh effect {glb}: {error:#}"));
                    }
                }
            }
        }
        "flying effects" => {
            let fly = FlyFile::parse(&folder.read_text(path)?).map_err(anyhow::Error::msg)?;
            for (what, reference) in fly.references() {
                checked.reference(folder, path, what, reference);
            }
        }
        "maps" => {
            // Every area as `view map` reads it: its rasters by their kind
            // and size, its file.
            let map = AssetMap::open(folder, path)?;
            for (what, reference) in map.file.references() {
                checked.reference(folder, path, what, reference);
            }
            map.atlas()?;
            let [w, h] = map.file.size;
            for y in 0..h {
                for x in 0..w {
                    if !map.has_area(x, y) {
                        continue;
                    }
                    *checked.files.entry("areas").or_default() += 1;
                    let area = map.check_area(x, y).and_then(|()| {
                        map.attributes(x, y)?;
                        map.minimap(x, y)
                    });
                    if let Err(error) = area {
                        checked.problem(path, format!("area {x} {y}: {error:#}"));
                    }
                }
            }
        }
        "area files" => {
            let area = AreaFile::parse(&folder.read_text(path)?).map_err(anyhow::Error::msg)?;
            for (what, reference) in area.references() {
                checked.reference(folder, path, what, reference);
            }
        }
        "glTF files" => {
            let bytes = folder.read(path)?;
            let gltf = Gltf::parse(&bytes)?;
            for index in 0..gltf.model_count() {
                let model = gltf.model(index)?;
                for texture in model.textures.iter().filter(|t| t.embedded.is_none()) {
                    let text = String::from_utf8_lossy(texture.file.as_bytes()).into_owned();
                    checked.reference(folder, path, "image", &text);
                }
                for texture in model.textures.iter().filter_map(|t| t.embedded) {
                    m2_render::png::decode_any(gltf.embedded_image(texture)?)?;
                }
            }
            gltf.animations()?;
        }
        "PNG images" => {
            m2_render::png::decode_any(&folder.read(path)?)?;
        }
        "sounds" if music.contains(path) => {
            let bytes = std::sync::Arc::from(folder.read(path)?);
            m2_audio::MusicStream::new(bytes)?.into_pcm()?;
        }
        "sounds" => {
            m2_audio::decode(&folder.read(path)?)?;
        }
        _ => {}
    }
    Ok(())
}
