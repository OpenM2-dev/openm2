//! The import's heavy work as jobs: a texture as a PNG, a GR2 file read
//! and then written as glTF, an area of a map and its rasters. A job reads
//! only the client's archives and what the job says, so it can run on
//! another thread, or in another worker with the client's files and keys
//! of its own; the import takes what the jobs did in their order, so it
//! writes the same files wherever they ran. It hands them to its
//! [`Helpers`]: [`Threads`] of this process, or a page's workers, which
//! get the jobs in the bytes [`encode_jobs`] makes and answer in those
//! [`answer`] makes.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use m2_assets::folder::check_path;
use m2_assets::{AssetError, AssetSink, Vfs};
use m2_formats::map::ambience::AmbienceSpot;
use m2_formats::map::area::AreaObject;
use m2_formats::model::Alpha;

use crate::{ReadModel, convert_texture, parallel, read_area_rasters, read_model, write_model};

/// A piece of the import's heavy work.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    /// The client texture `source` (DDS, TGA or JPEG) as a PNG at `png`.
    Texture {
        /// The client file.
        source: Vec<u8>,
        /// Its place in the folder.
        png: String,
    },
    /// The GR2 file `gr2` read and kept for its [`Job::WriteModel`].
    ReadModel {
        /// The client file.
        gr2: Vec<u8>,
    },
    /// The GR2 file `gr2`, read where this job runs, as a GLB file at
    /// `path`: read back and compared with the curves, then written.
    WriteModel {
        /// The client file.
        gr2: Vec<u8>,
        /// Its place in the folder.
        path: String,
        /// Each model's textures, as [`Done::ReadModel`] gave them; none
        /// for a texture without a safe path, which stays as it is read.
        places: Vec<Vec<Option<Placed>>>,
    },
    /// Area (`x`, `y`) of the client's map in `folder`, whose map file is
    /// at `map`: read, and its rasters written.
    Area {
        /// The client's map folder.
        folder: Vec<u8>,
        /// The map file's place in the folder.
        map: String,
        /// The area's x among the map's areas.
        x: u32,
        /// Its y.
        y: u32,
        /// The map's height scale, for the water's heights.
        height_scale: f32,
    },
}

/// A model's texture as the import placed it.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// Its alpha, as its format has it.
    pub alpha: Alpha,
    /// The PNG, relative to the model's file; empty when it wasn't
    /// written, which leaves its meshes untextured, white, as the client
    /// draws a texture it can't find or read.
    pub file: String,
}

/// What a job did.
#[derive(Debug, PartialEq)]
pub enum Done {
    /// The texture's alpha, as its format has it, and the PNG's size, or
    /// why it wasn't written.
    Texture {
        /// Its alpha.
        alpha: Alpha,
        /// The bytes written, or why none were.
        written: Result<u64, String>,
    },
    /// The textures each model of the GR2 file names (as it names them,
    /// and the client file found), or why it didn't read.
    ReadModel(Result<Vec<Vec<FoundTexture>>, String>),
    /// The GLB file written, or why it wasn't.
    WriteModel(ModelDone),
    /// The area read and its rasters written; none when the map has no
    /// such area.
    Area(Option<AreaRead>),
}

/// A texture's name as a model gives it, and the client file found for it.
pub type FoundTexture = (Vec<u8>, Option<Vec<u8>>);

/// A GR2 file written as a GLB file, or why it wasn't, for the tally.
#[derive(Debug, PartialEq)]
pub struct ModelDone {
    /// The client file.
    pub gr2: Vec<u8>,
    /// Its place in the folder.
    pub path: String,
    /// What went wrong, by line; it may be written all the same.
    pub failures: Vec<String>,
    /// Written: its bytes, models and animations.
    pub written: Option<(u64, usize, usize)>,
    /// Curve values compared.
    pub compared: u64,
    /// The largest difference between a track and its GR2 curve, relative
    /// to the curve's largest control, and where.
    pub worst: (f32, String),
}

/// An area of a map read and its rasters written.
#[derive(Debug, PartialEq)]
pub struct AreaRead {
    /// The area's x among the map's areas.
    pub x: u32,
    /// Its y.
    pub y: u32,
    /// Its folder in the asset folder.
    pub place: String,
    /// What stands in it; none when it didn't read or its heights or tiles
    /// weren't written, and it is left out.
    pub area: Option<AreaContent>,
    /// Each water layer's height, metres.
    pub water: Vec<f64>,
    /// The rasters written, and their sizes.
    pub written: Vec<(String, u64)>,
    /// What went wrong, by line.
    pub failures: Vec<String>,
}

/// What stands in an area of a map.
#[derive(Debug, PartialEq)]
pub struct AreaContent {
    /// Its objects, in the client's order.
    pub objects: Vec<AreaObject>,
    /// Its sound spots, in the client's order.
    pub spots: Vec<AmbienceSpot>,
}

/// What a helper keeps from job to job: the GR2 files read, until written.
#[derive(Default)]
pub struct Kept(Mutex<HashMap<Vec<u8>, ReadModel>>);

impl Kept {
    fn models(&self) -> std::sync::MutexGuard<'_, HashMap<Vec<u8>, ReadModel>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Job {
    /// Does the job on the client's archives `vfs`, writing its files into
    /// `out`, and keeping in `kept` what a later job needs.
    pub fn run(self, vfs: &Vfs, out: &dyn AssetSink, kept: &Kept) -> Result<Done> {
        Ok(match self {
            Self::Texture { source, png } => {
                let converted = convert_texture(vfs, &source);
                let alpha = converted
                    .as_ref()
                    .map_or(Alpha::Opaque, |(_, alpha)| *alpha);
                let written = converted
                    .and_then(|(bytes, _)| {
                        out.write(&png, &bytes)?;
                        Ok(bytes.len() as u64)
                    })
                    .map_err(|error| format!("{error:#}"));
                Done::Texture { alpha, written }
            }
            Self::ReadModel { gr2 } => Done::ReadModel(read_model(vfs, &gr2).map(|read| {
                let textures = read.textures.clone();
                kept.models().insert(gr2, read);
                textures
            })),
            Self::WriteModel { gr2, path, places } => {
                let read = kept.models().remove(&gr2).with_context(|| {
                    format!("{} was written where it wasn't read", gr2.escape_ascii())
                })?;
                Done::WriteModel(write_model(out, gr2, path, read, &places))
            }
            Self::Area {
                folder,
                map,
                x,
                y,
                height_scale,
            } => Done::Area(read_area_rasters(
                vfs,
                out,
                &folder,
                &map,
                height_scale,
                x,
                y,
            )),
        })
    }

    /// The GR2 file a job keeps or takes from its helper's [`Kept`]: a
    /// [`Job::WriteModel`] goes where the [`Job::ReadModel`] of its file
    /// went.
    pub fn model(&self) -> Option<&[u8]> {
        match self {
            Self::ReadModel { gr2 } | Self::WriteModel { gr2, .. } => Some(gr2),
            Self::Texture { .. } | Self::Area { .. } => None,
        }
    }
}

/// Where the import's jobs run.
pub trait Helpers {
    /// Runs `jobs`, each writing its files where the import writes, and
    /// gives what each did, in their order; a [`Job::WriteModel`] where the
    /// [`Job::ReadModel`] of its file ran ([`Job::model`]).
    fn run<'h>(&'h self, jobs: Vec<Job>) -> Waiting<'h>;
}

/// What the jobs did, once they did it ([`Helpers::run`]).
pub type Waiting<'h> = Pin<Box<dyn Future<Output = Result<Vec<Done>>> + 'h>>;

/// The jobs on threads of this process, which answer at once: the
/// desktop's helpers, and a page's when it starts no workers.
pub struct Threads<'a> {
    vfs: &'a Vfs,
    out: &'a dyn AssetSink,
    threads: usize,
    kept: Kept,
}

impl<'a> Threads<'a> {
    /// Up to `threads` threads at once, on the client's archives `vfs`,
    /// writing into `out`.
    pub fn new(vfs: &'a Vfs, out: &'a dyn AssetSink, threads: usize) -> Self {
        Self {
            vfs,
            out,
            threads: threads.max(1),
            kept: Kept::default(),
        }
    }
}

impl Helpers for Threads<'_> {
    fn run<'h>(&'h self, jobs: Vec<Job>) -> Waiting<'h> {
        let done = parallel(self.threads, jobs, |job| {
            job.run(self.vfs, self.out, &self.kept)
        });
        Box::pin(std::future::ready(done.into_iter().collect()))
    }
}

/// What a job did where it ran, with the files it wrote there, for the
/// import's sink ([`answer`]).
#[derive(Debug, PartialEq)]
pub struct Answer {
    /// What it did.
    pub done: Done,
    /// The files it wrote, in order: (path, bytes).
    pub files: Vec<(String, Vec<u8>)>,
}

/// Jobs as a helper elsewhere gets them ([`answer`]).
pub fn encode_jobs<'j>(jobs: impl ExactSizeIterator<Item = &'j Job>) -> Vec<u8> {
    let mut put = Put::default();
    put.count(jobs.len());
    for job in jobs {
        put.job(job);
    }
    put.0
}

/// The jobs [`encode_jobs`] made, done on the client's archives `vfs`
/// (keeping in `kept` what a later job needs): what each did and the files
/// it wrote, for [`decode_answers`].
pub fn answer(vfs: &Vfs, kept: &Kept, jobs: &[u8]) -> Result<Vec<u8>> {
    let mut take = Take(jobs);
    let count = take.count()?;
    let mut put = Put::default();
    put.count(count);
    for _ in 0..count {
        let job = take.job()?;
        let out = Collected::default();
        let done = job.run(vfs, &out, kept)?;
        put.done(&done);
        let files = out.0.into_inner().unwrap_or_else(PoisonError::into_inner);
        put.count(files.len());
        for (path, bytes) in &files {
            put.text(path);
            put.bytes(bytes);
        }
    }
    take.end()?;
    Ok(put.0)
}

/// What [`answer`] gave.
pub fn decode_answers(bytes: &[u8]) -> Result<Vec<Answer>> {
    let mut take = Take(bytes);
    let mut answers = Vec::new();
    for _ in 0..take.count()? {
        let done = take.done()?;
        let mut files = Vec::new();
        for _ in 0..take.count()? {
            files.push((take.text()?, take.bytes()?));
        }
        answers.push(Answer { done, files });
    }
    take.end()?;
    Ok(answers)
}

/// The files a job writes where it runs, kept for its answer.
#[derive(Default)]
struct Collected(Mutex<Vec<(String, Vec<u8>)>>);

impl AssetSink for Collected {
    fn write(&self, path: &str, data: &[u8]) -> Result<(), AssetError> {
        check_path(path).map_err(|reason| AssetError::UnsafePath {
            name: path.into(),
            reason,
        })?;
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path.to_owned(), data.to_vec()));
        Ok(())
    }
}

/// Bytes being put together: numbers little-endian, a run of bytes or a
/// list after its length.
#[derive(Default)]
struct Put(Vec<u8>);

impl Put {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.0.extend(value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend(value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn count(&mut self, count: usize) {
        self.u64(count as u64);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.count(bytes.len());
        self.0.extend_from_slice(bytes);
    }

    fn text(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }

    fn texts(&mut self, texts: &[String]) {
        self.count(texts.len());
        for text in texts {
            self.text(text);
        }
    }

    fn alpha(&mut self, alpha: Alpha) {
        self.u8(match alpha {
            Alpha::AsFile => 0,
            Alpha::Opaque => 1,
            Alpha::Mask => 2,
        });
    }

    fn floats<const N: usize>(&mut self, values: [f32; N]) {
        for value in values {
            self.f32(value);
        }
    }

    fn job(&mut self, job: &Job) {
        match job {
            Job::Texture { source, png } => {
                self.u8(0);
                self.bytes(source);
                self.text(png);
            }
            Job::ReadModel { gr2 } => {
                self.u8(1);
                self.bytes(gr2);
            }
            Job::WriteModel { gr2, path, places } => {
                self.u8(2);
                self.bytes(gr2);
                self.text(path);
                self.count(places.len());
                for model in places {
                    self.count(model.len());
                    for place in model {
                        match place {
                            None => self.u8(0),
                            Some(placed) => {
                                self.u8(1);
                                self.alpha(placed.alpha);
                                self.text(&placed.file);
                            }
                        }
                    }
                }
            }
            Job::Area {
                folder,
                map,
                x,
                y,
                height_scale,
            } => {
                self.u8(3);
                self.bytes(folder);
                self.text(map);
                self.u32(*x);
                self.u32(*y);
                self.f32(*height_scale);
            }
        }
    }

    fn done(&mut self, done: &Done) {
        match done {
            Done::Texture { alpha, written } => {
                self.u8(0);
                self.alpha(*alpha);
                match written {
                    Ok(size) => {
                        self.u8(1);
                        self.u64(*size);
                    }
                    Err(why) => {
                        self.u8(0);
                        self.text(why);
                    }
                }
            }
            Done::ReadModel(read) => {
                self.u8(1);
                match read {
                    Ok(models) => {
                        self.u8(1);
                        self.count(models.len());
                        for textures in models {
                            self.count(textures.len());
                            for (artist, found) in textures {
                                self.bytes(artist);
                                match found {
                                    None => self.u8(0),
                                    Some(found) => {
                                        self.u8(1);
                                        self.bytes(found);
                                    }
                                }
                            }
                        }
                    }
                    Err(why) => {
                        self.u8(0);
                        self.text(why);
                    }
                }
            }
            Done::WriteModel(done) => {
                self.u8(2);
                self.bytes(&done.gr2);
                self.text(&done.path);
                self.texts(&done.failures);
                match done.written {
                    None => self.u8(0),
                    Some((size, models, animations)) => {
                        self.u8(1);
                        self.u64(size);
                        self.count(models);
                        self.count(animations);
                    }
                }
                self.u64(done.compared);
                self.f32(done.worst.0);
                self.text(&done.worst.1);
            }
            Done::Area(None) => self.u8(3),
            Done::Area(Some(read)) => {
                self.u8(4);
                self.u32(read.x);
                self.u32(read.y);
                self.text(&read.place);
                match &read.area {
                    None => self.u8(0),
                    Some(area) => {
                        self.u8(1);
                        self.count(area.objects.len());
                        for object in &area.objects {
                            self.floats(object.position);
                            self.u32(object.property);
                            self.floats(object.rotation);
                            self.f32(object.height_offset);
                        }
                        self.count(area.spots.len());
                        for spot in &area.spots {
                            self.floats(spot.position);
                            self.u32(spot.property);
                            self.f32(spot.range);
                            self.f32(spot.full_volume);
                        }
                    }
                }
                self.count(read.water.len());
                for height in &read.water {
                    self.u64(height.to_bits());
                }
                self.count(read.written.len());
                for (path, size) in &read.written {
                    self.text(path);
                    self.u64(*size);
                }
                self.texts(&read.failures);
            }
        }
    }
}

/// Bytes [`Put`] put together, taken apart.
struct Take<'b>(&'b [u8]);

impl Take<'_> {
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or_else(|| anyhow!("the helpers' bytes end early"))?;
        self.0 = rest;
        Ok(*head)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// A length or a count: never more than the bytes left, so a damaged
    /// one can't ask for more memory than they hold.
    fn count(&mut self) -> Result<usize> {
        let count = self.u64()?;
        usize::try_from(count)
            .ok()
            .filter(|count| *count <= self.0.len())
            .ok_or_else(|| anyhow!("the helpers' bytes count {count} with fewer left"))
    }

    fn bytes(&mut self) -> Result<Vec<u8>> {
        let len = self.count()?;
        let (bytes, rest) = self
            .0
            .split_at_checked(len)
            .ok_or_else(|| anyhow!("the helpers' bytes end early"))?;
        self.0 = rest;
        Ok(bytes.to_vec())
    }

    fn text(&mut self) -> Result<String> {
        String::from_utf8(self.bytes()?).context("the helpers' bytes hold a text that isn't UTF-8")
    }

    fn texts(&mut self) -> Result<Vec<String>> {
        (0..self.count()?).map(|_| self.text()).collect()
    }

    fn flag(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => bail!("the helpers' bytes hold {other} for yes or no"),
        }
    }

    fn alpha(&mut self) -> Result<Alpha> {
        Ok(match self.u8()? {
            0 => Alpha::AsFile,
            1 => Alpha::Opaque,
            2 => Alpha::Mask,
            other => bail!("the helpers' bytes hold alpha {other}"),
        })
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut values = [0.0; N];
        for value in &mut values {
            *value = self.f32()?;
        }
        Ok(values)
    }

    fn end(&self) -> Result<()> {
        if !self.0.is_empty() {
            bail!("the helpers' bytes go on past their end");
        }
        Ok(())
    }

    fn job(&mut self) -> Result<Job> {
        Ok(match self.u8()? {
            0 => Job::Texture {
                source: self.bytes()?,
                png: self.text()?,
            },
            1 => Job::ReadModel { gr2: self.bytes()? },
            2 => {
                let gr2 = self.bytes()?;
                let path = self.text()?;
                let mut places = Vec::new();
                for _ in 0..self.count()? {
                    let mut model = Vec::new();
                    for _ in 0..self.count()? {
                        model.push(if self.flag()? {
                            Some(Placed {
                                alpha: self.alpha()?,
                                file: self.text()?,
                            })
                        } else {
                            None
                        });
                    }
                    places.push(model);
                }
                Job::WriteModel { gr2, path, places }
            }
            3 => Job::Area {
                folder: self.bytes()?,
                map: self.text()?,
                x: self.u32()?,
                y: self.u32()?,
                height_scale: self.f32()?,
            },
            other => bail!("the helpers' bytes hold job {other}"),
        })
    }

    fn done(&mut self) -> Result<Done> {
        Ok(match self.u8()? {
            0 => Done::Texture {
                alpha: self.alpha()?,
                written: if self.flag()? {
                    Ok(self.u64()?)
                } else {
                    Err(self.text()?)
                },
            },
            1 => Done::ReadModel(if self.flag()? {
                let mut models = Vec::new();
                for _ in 0..self.count()? {
                    let mut textures = Vec::new();
                    for _ in 0..self.count()? {
                        let artist = self.bytes()?;
                        let found = if self.flag()? {
                            Some(self.bytes()?)
                        } else {
                            None
                        };
                        textures.push((artist, found));
                    }
                    models.push(textures);
                }
                Ok(models)
            } else {
                Err(self.text()?)
            }),
            2 => Done::WriteModel(ModelDone {
                gr2: self.bytes()?,
                path: self.text()?,
                failures: self.texts()?,
                written: if self.flag()? {
                    Some((self.u64()?, self.count_of()?, self.count_of()?))
                } else {
                    None
                },
                compared: self.u64()?,
                worst: (self.f32()?, self.text()?),
            }),
            3 => Done::Area(None),
            4 => {
                let (x, y, place) = (self.u32()?, self.u32()?, self.text()?);
                let area = if self.flag()? {
                    let mut objects = Vec::new();
                    for _ in 0..self.count()? {
                        objects.push(AreaObject {
                            position: self.floats()?,
                            property: self.u32()?,
                            rotation: self.floats()?,
                            height_offset: self.f32()?,
                            extra: Vec::new(),
                        });
                    }
                    let mut spots = Vec::new();
                    for _ in 0..self.count()? {
                        spots.push(AmbienceSpot {
                            position: self.floats()?,
                            property: self.u32()?,
                            range: self.f32()?,
                            full_volume: self.f32()?,
                        });
                    }
                    Some(AreaContent { objects, spots })
                } else {
                    None
                };
                let water = (0..self.count()?)
                    .map(|_| Ok(f64::from_bits(self.u64()?)))
                    .collect::<Result<_>>()?;
                let written = (0..self.count()?)
                    .map(|_| Ok((self.text()?, self.u64()?)))
                    .collect::<Result<_>>()?;
                Done::Area(Some(AreaRead {
                    x,
                    y,
                    place,
                    area,
                    water,
                    written,
                    failures: self.texts()?,
                }))
            }
            other => bail!("the helpers' bytes hold answer {other}"),
        })
    }

    /// A number of things counted, not bounded by the bytes left.
    fn count_of(&mut self) -> Result<usize> {
        let count = self.u64()?;
        usize::try_from(count).map_err(|_| anyhow!("the helpers' bytes count {count}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(done: Done) {
        let mut put = Put::default();
        put.done(&done);
        let mut take = Take(&put.0);
        assert_eq!(take.done().ok(), Some(done));
        assert!(take.end().is_ok());
    }

    #[test]
    fn jobs_read_back_as_they_were_put() {
        let jobs = vec![
            Job::Texture {
                source: b"d:/ymir work/a b.dds".to_vec(),
                png: "ymir work/a b.png".into(),
            },
            Job::ReadModel {
                gr2: vec![0xff, b'/', 0],
            },
            Job::WriteModel {
                gr2: b"x.gr2".to_vec(),
                path: "x.glb".into(),
                places: vec![
                    vec![
                        Some(Placed {
                            alpha: Alpha::Mask,
                            file: "x.png".into(),
                        }),
                        None,
                    ],
                    Vec::new(),
                    vec![Some(Placed {
                        alpha: Alpha::AsFile,
                        file: String::new(),
                    })],
                ],
            },
            Job::Area {
                folder: b"map".to_vec(),
                map: "map/map.toml".into(),
                x: 3,
                y: 7,
                height_scale: 0.5,
            },
        ];
        let bytes = encode_jobs(jobs.iter());
        let mut take = Take(&bytes);
        let count = take.count().ok();
        assert_eq!(count, Some(jobs.len()));
        for job in &jobs {
            assert_eq!(take.job().ok().as_ref(), Some(job));
        }
        assert!(take.end().is_ok());
    }

    #[test]
    fn what_jobs_did_reads_back_as_it_was_put() {
        round_trip(Done::Texture {
            alpha: Alpha::Opaque,
            written: Ok(1234),
        });
        round_trip(Done::Texture {
            alpha: Alpha::Mask,
            written: Err("it doesn't read".into()),
        });
        round_trip(Done::ReadModel(Ok(vec![
            vec![(b"a.dds".to_vec(), Some(b"d:/a.dds".to_vec()))],
            vec![(b"b.tga".to_vec(), None)],
        ])));
        round_trip(Done::ReadModel(Err("not a GR2 file".into())));
        round_trip(Done::WriteModel(ModelDone {
            gr2: b"x.gr2".to_vec(),
            path: "x.glb".into(),
            failures: vec!["one".into(), "two".into()],
            written: Some((99, 2, 3)),
            compared: 1 << 40,
            worst: (1.5e-6, "x.gr2 bone".into()),
        }));
        round_trip(Done::Area(None));
        round_trip(Done::Area(Some(AreaRead {
            x: 1,
            y: 2,
            place: "map/001002/".into(),
            area: Some(AreaContent {
                objects: vec![AreaObject {
                    position: [1.0, -2.0, 3.5],
                    property: 77,
                    rotation: [0.0, 90.0, f32::MIN_POSITIVE],
                    height_offset: -4.0,
                    extra: Vec::new(),
                }],
                spots: vec![AmbienceSpot {
                    position: [5.0, 6.0, 7.0],
                    property: 8,
                    range: 3300.0,
                    full_volume: 0.25,
                }],
            }),
            water: vec![0.1, -12.75],
            written: vec![("map/001002/heights.png".into(), 4096)],
            failures: vec!["area 1 2's picture: damaged".into()],
        })));
        round_trip(Done::Area(Some(AreaRead {
            x: 0,
            y: 0,
            place: String::new(),
            area: None,
            water: Vec::new(),
            written: Vec::new(),
            failures: Vec::new(),
        })));
    }

    #[test]
    fn bytes_cut_short_or_with_more_do_not_read() {
        let bytes = encode_jobs(
            [Job::Area {
                folder: b"map".to_vec(),
                map: "map/map.toml".into(),
                x: 3,
                y: 7,
                height_scale: 0.5,
            }]
            .iter(),
        );
        for end in 0..bytes.len() {
            let mut take = Take(bytes.get(..end).unwrap_or_default());
            let read = take.count().and_then(|_| take.job());
            assert!(read.is_err(), "cut at {end}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        let mut take = Take(&longer);
        assert!(take.count().is_ok() && take.job().is_ok());
        assert!(take.end().is_err());
        // A count larger than the bytes left asks for nothing.
        let mut take = Take(&[0xff; 8]);
        assert!(take.count().is_err());
    }
}
