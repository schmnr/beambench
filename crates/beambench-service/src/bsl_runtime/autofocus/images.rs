//! Opt-in, local snapshots of the exact native frames passed to the detector.
//! Never encode images or wait for the disk while the lift can still move.
use image::{
    ImageEncoder, RgbImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};
use uuid::Uuid;

struct Pair {
    number: usize,
    red: RgbImage,
    both: RgbImage,
}

impl Pair {
    fn save(self, dir: &Path) -> io::Result<()> {
        for (name, image) in [("red-only", self.red), ("both", self.both)] {
            let path = dir.join(format!("{:04}-{name}.png", self.number));
            let mut writer = BufWriter::new(File::create_new(path)?);
            PngEncoder::new_with_quality(&mut writer, CompressionType::Fast, FilterType::NoFilter)
                .write_image(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(io::Error::other)?;
            writer.flush()?;
        }
        Ok(())
    }
}

pub(super) struct Recorder {
    pub(super) id: Uuid,
    tx: mpsc::SyncSender<Pair>,
    worker: thread::JoinHandle<io::Result<()>>,
    number: usize,
    pending: Option<Pair>,
}

impl Recorder {
    pub(super) fn start(root: PathBuf) -> io::Result<Self> {
        let id = Uuid::new_v4();
        let dir = root.join("focus-traces").join(id.to_string());
        let (tx, rx) = mpsc::sync_channel::<Pair>(1);
        let worker = thread::Builder::new()
            .name("focus-images".into())
            .spawn(move || {
                std::fs::create_dir_all(&dir)?;
                for pair in rx {
                    pair.save(&dir)?;
                }
                Ok(())
            })?;
        Ok(Self {
            id,
            tx,
            worker,
            number: 0,
            pending: None,
        })
    }

    // Each native pair is about 46 MiB. Bound the queue even on slow storage.
    // Keep the final pair (including a rejected one) until it can be written.
    pub(super) fn capture(&mut self, red: &RgbImage, both: &RgbImage) -> (usize, Option<usize>) {
        let skipped = self.pending.take().and_then(|pair| {
            let number = pair.number;
            self.tx.try_send(pair).err().map(|_| number)
        });
        self.number += 1;
        self.pending = Some(Pair {
            number: self.number,
            red: red.clone(),
            both: both.clone(),
        });
        (self.number, skipped)
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if let Some(pair) = self.pending {
            // On disconnect the worker's result below contains the disk error.
            let _ = self.tx.send(pair);
        }
        drop(self.tx);
        self.worker
            .join()
            .map_err(|_| io::Error::other("Focus image writer stopped."))?
    }
}
