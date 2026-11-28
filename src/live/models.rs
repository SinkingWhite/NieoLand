use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Whisper,
    SenseVoice,
}

pub struct Spec {
    pub id: &'static str,
    pub title: &'static str,
    pub kind: Kind,
    folder: &'static str,
    repo: &'static str,
    files: &'static [(&'static str, u64)],
}

pub const MODELS: &[Spec] = &[
    Spec { id: "whisper-base", title: "Whisper base INT8", kind: Kind::Whisper,
        folder: "whisper-base-int8",
        repo: "csukuangfj/sherpa-onnx-whisper-base/resolve/bb53ee204431c90d314c1cc08d28d23e5b7927cc",
        files: &[("base-encoder.int8.onnx",29_120_534),("base-decoder.int8.onnx",130_672_026),("base-tokens.txt",816_730)] },
    Spec { id: "sensevoice-small", title: "SenseVoice Small INT8", kind: Kind::SenseVoice,
        folder: "sensevoice-small-int8",
        repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07",
        files: &[("model.int8.onnx",239_233_841),("tokens.txt",315_894)] },
];

pub fn selected(id: &str) -> Result<&'static Spec, String> {
    MODELS
        .iter()
        .find(|model| model.id == id)
        .ok_or_else(|| "请选择有效的字幕识别模型".into())
}

pub fn root() -> PathBuf {
    crate::settings::data_dir().join("models")
}

pub(super) struct Resource {
    pub path: PathBuf,
    pub repo: &'static str,
    pub name: &'static str,
    pub size: u64,
}

#[derive(Clone)]
pub(super) struct Paths {
    pub kind: Kind,
    pub model: PathBuf,
    pub decoder: PathBuf,
    pub tokens: PathBuf,
}

impl Spec {
    pub fn megabytes(&self) -> f64 {
        (self.files.iter().map(|(_, size)| size).sum::<u64>() + 643_854) as f64 / 1e6
    }
    pub fn ready(&self) -> bool {
        self.resources(&root())
            .iter()
            .all(|file| super::file_size(&file.path) == file.size)
    }
    pub fn directory(&self) -> PathBuf {
        root().join(self.folder)
    }
    pub(super) fn paths(&self, root: &Path) -> Paths {
        let folder = root.join(self.folder);
        Paths {
            kind: self.kind,
            model: folder.join(self.files[0].0),
            decoder: folder.join(if self.kind == Kind::Whisper {
                self.files[1].0
            } else {
                self.files[0].0
            }),
            tokens: folder.join(self.files.last().unwrap().0),
        }
    }
    pub(super) fn resources(&self, root: &Path) -> Vec<Resource> {
        let mut files: Vec<_> = self
            .files
            .iter()
            .map(|(name, size)| Resource {
                path: root.join(self.folder).join(name),
                repo: self.repo,
                name,
                size: *size,
            })
            .collect();
        files.push(Resource {
            path: root.join("silero_vad.onnx"),
            repo: super::SILERO,
            name: "silero_vad.onnx",
            size: 643_854,
        });
        files
    }
    pub(super) fn license(&self) -> &'static str {
        match self.kind {
            Kind::Whisper => include_str!("../../assets/whisper.LICENSE"),
            Kind::SenseVoice => include_str!("../../assets/sensevoice-model.LICENSE"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_catalog_keeps_separate_caches_and_pinned_resources() {
        let root = Path::new("models");
        let whisper = &MODELS[0];
        let sense = &MODELS[1];
        assert_ne!(whisper.paths(root).model, sense.paths(root).model);
        assert_eq!(whisper.resources(root).len(), 4);
        assert_eq!(sense.resources(root).len(), 3);
        assert_eq!(
            sense.paths(root).tokens,
            root.join("sensevoice-small-int8/tokens.txt")
        );
        assert!(selected("unknown").is_err());
    }
}
