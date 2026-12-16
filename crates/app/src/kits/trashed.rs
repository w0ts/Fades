//! Kits and their sounds on their way to the trash and back. The files are
//! moved on the trash's thread; the library of kits changes only once they
//! are there, so what the trash refuses stays as it was.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

use super::{DEFAULT_KNOBS, Kit, KitLibrary, KitSound};
use crate::trash::{LostSound, What};

/// What became of a kit's folder, or of a file in one.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// It is in the trash, or gone.
    Gone(PathBuf),
    /// It is back, at this place.
    Back(PathBuf, What),
}

fn name_of(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

impl KitLibrary {
    /// The folder of kit `id`, for the trash.
    pub fn kit_to_trash(&self, id: &str) -> anyhow::Result<(PathBuf, What)> {
        let name = self.find(id).context("no such kit")?.kit.name.clone();
        Ok((self.folder(id), What::Kit { name }))
    }

    /// The file of a kit's sound, for the trash. None when another sound of
    /// the kit plays it too: the sound alone is taken out, here.
    pub fn sound_to_trash(
        &mut self,
        id: &str,
        index: usize,
    ) -> anyhow::Result<Option<(PathBuf, What)>> {
        let mut kit = self.find(id).context("no such kit")?.kit.clone();
        let sound = kit.sounds.get(index).context("no such sound")?.clone();
        if kit.sounds.iter().filter(|s| s.file == sound.file).count() > 1 {
            kit.sounds.remove(index);
            self.save(id, &kit)?;
            return Ok(None);
        }
        let file = self.folder(id).join(&sound.file);
        let lost = LostSound {
            kit: kit.name,
            sound,
        };
        Ok(Some((file, What::KitSound(Box::new(lost)))))
    }

    /// Takes in what became of a file of the kits.
    pub fn take_change(&mut self, change: Change) -> anyhow::Result<()> {
        self.decoded.clear();
        match change {
            Change::Back(file, What::KitSound(lost)) => self.take_sound_back(&file, *lost),
            Change::Gone(path) if path.parent() != Some(&self.dir) => self.drop_sound(&path),
            Change::Gone(_) | Change::Back(..) => {
                self.reload();
                Ok(())
            }
        }
    }

    /// The kit a file is in, by its folder.
    fn id_of(&self, file: &Path) -> Option<String> {
        let folder = file.parent()?;
        let id = name_of(folder).filter(|_| folder.parent() == Some(&self.dir))?;
        Some(id.to_owned())
    }

    fn drop_sound(&mut self, file: &Path) -> anyhow::Result<()> {
        let id = self.id_of(file).context("not a kit's file")?;
        // The kit may have gone meanwhile.
        let Some(mut kit) = self.find(&id).map(|k| k.kit.clone()) else {
            return Ok(());
        };
        kit.sounds
            .retain(|s| Some(s.file.as_str()) != name_of(file));
        self.save(&id, &kit)
    }

    /// The sound is the last of its kit again; of a kit that is gone, the
    /// only one of a new kit with its name.
    fn take_sound_back(&mut self, file: &Path, lost: LostSound) -> anyhow::Result<()> {
        let id = self.id_of(file).context("not a kit's file")?;
        let mut kit = self.find(&id).map_or_else(
            || Kit {
                name: lost.kit,
                author: String::new(),
                knobs: DEFAULT_KNOBS,
                sounds: Vec::new(),
            },
            |k| k.kit.clone(),
        );
        kit.sounds.push(KitSound {
            file: name_of(file).context("unusable file name")?.to_owned(),
            ..lost.sound
        });
        self.save(&id, &kit)
    }
}

#[cfg(test)]
mod tests;
