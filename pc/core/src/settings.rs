//! Persistent panel settings. The streaming worker takes a copy at negotiation.
use psvrp_protocol::VideoLayout;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub fn persist(value: &impl Serialize, path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut out = fs::File::create_new(&temp)?;
    let result = (|| {
        out.write_all(&serde_json::to_vec_pretty(value)?)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub share_inputs: bool,
}

impl Preferences {
    pub fn load(path: &Path) -> Self {
        match fs::read(path).and_then(|bytes| Ok(serde_json::from_slice(&bytes)?)) {
            Ok(saved) => saved,
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    eprintln!("input sharing disabled, cannot load preferences: {err}");
                }
                Self::default()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    /// Half-percent units relative to a 3840x3552 eye. Retains exact v1
    /// dimensions, including old 5% steps that now fall on a half percent.
    pub scale: u16,
    pub foveated: bool,
    #[serde(default)]
    pub quad_views: bool,
    pub outer: u16,
    pub inner: u16,
    pub preset: u16,
    pub mbps: u16,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            scale: 100,
            foveated: false,
            quad_views: false,
            outer: 33,
            inner: 100,
            preset: 1,
            mbps: 100,
        }
    }
}

impl Video {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        Self::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        // Discard retired fields only on disk, leaving the IPC schema strict.
        let mut stored: serde_json::Value = serde_json::from_slice(bytes)?;
        if let Some(fields) = stored.as_object_mut() {
            fields.remove("eye_tracking");
            fields.remove("openvr_gaze");
            fields.remove("quad_rules");
        }
        let video: Self = serde_json::from_value(stored)?;
        video.layout()?;
        Ok(video)
    }
    pub fn layout(&self) -> io::Result<VideoLayout> {
        if self.quad_views && !self.foveated {
            return Err(io::Error::other("开启 Quad Views 需要先开启注视点编码。"));
        }
        if !(50..=400).contains(&self.scale)
            || !self.scale.is_multiple_of(5)
            || !(75..=100).contains(&self.inner)
            || !(25..=67).contains(&self.outer)
            || !matches!(self.preset, 1 | 3 | 5)
            || !(10..=500).contains(&self.mbps)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "画面设置超出范围，请重新选择。",
            ));
        }
        let scaled = |n: u16| ((u32::from(n) * u32::from(self.scale) + 800) / 1600 * 8) as u16;
        Ok(VideoLayout {
            render_width: scaled(VideoLayout::NATIVE_WIDTH),
            render_height: scaled(VideoLayout::NATIVE_HEIGHT),
            inner: if self.foveated { self.inner * 10 } else { 1000 },
            outer: if self.foveated {
                match self.outer {
                    33 => 333,
                    67 => 667,
                    p => p * 10,
                }
            } else {
                1000
            },
        })
    }

    #[cfg(windows)]
    pub fn config(&self) -> io::Result<psvrp_channel::Config> {
        let v = self.layout()?;
        let h = v.hello()?;
        Ok(psvrp_channel::Config {
            eye_tracking: true,
            openvr_gaze: true,
            render: [v.render_width.into(), v.render_height.into()],
            coded: [h.width.into(), h.height.into()],
            density: [v.inner.into(), v.outer.into()],
            preset: self.preset.into(),
            mbps: self.mbps.into(),
            fps: h.fps.into(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrate_retired_controls_and_always_offer_openvr_gaze() -> io::Result<()> {
        for foveated in [false, true] {
            let mut stored = serde_json::json!({"foveated":foveated,"scale":115,"inner":87,"outer":42,"preset":3,"mbps":120});
            assert_eq!(
                Video::decode(&serde_json::to_vec(&stored)?)?.foveated,
                foveated
            );
            stored["eye_tracking"] = false.into();
            stored["quad_rules"] = serde_json::json!([{"exe":"Game.exe","mode":"off"}]);
            stored["quad_views"] = foveated.into();
            for openvr_gaze in [false, true] {
                stored["openvr_gaze"] = openvr_gaze.into();
                let v = Video::decode(&serde_json::to_vec(&stored)?)?;
                assert_eq!((v.foveated, v.quad_views), (foveated, foveated));
                assert_eq!(
                    (v.scale, v.inner, v.outer, v.preset, v.mbps),
                    (115, 87, 42, 3, 120)
                );
                #[cfg(windows)]
                assert!(v.config()?.eye_tracking && v.config()?.openvr_gaze);
                let output = serde_json::to_value(v)?;
                for key in ["eye_tracking", "openvr_gaze", "quad_rules"] {
                    assert!(output.get(key).is_none());
                }
                assert_eq!(serde_json::from_value::<Video>(output)?, v);
            }
        }
        assert!(
            Video {
                quad_views: true,
                ..Video::default()
            }
            .layout()
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn all_panel_steps_match_wire_bounds() {
        for scale in (50..=400).step_by(5) {
            for outer in 25..=67 {
                for inner in 75..=100 {
                    let v = Video {
                        scale,
                        inner,
                        outer,
                        foveated: true,
                        ..Video::default()
                    };
                    let layout = v.layout().unwrap();
                    let h = layout.hello().unwrap();
                    assert!(h.width.is_multiple_of(16) && h.height.is_multiple_of(8));
                    assert!(h.width < 2 * layout.render_width && h.height < layout.render_height);
                    #[cfg(windows)]
                    assert_eq!(
                        v.config().unwrap().coded,
                        [u32::from(h.width), u32::from(h.height)]
                    );
                }
            }
        }
        assert_eq!(
            Video::default().layout().unwrap().hello().unwrap(),
            psvrp_protocol::Hello::default()
        );
        for v in [
            Video {
                outer: 80,
                ..Video::default()
            },
            Video {
                inner: 10,
                ..Video::default()
            },
            Video {
                scale: 101,
                ..Video::default()
            },
            Video {
                scale: 405,
                ..Video::default()
            },
            Video {
                preset: 8,
                ..Video::default()
            },
            Video {
                mbps: 0,
                ..Video::default()
            },
        ] {
            assert!(v.layout().is_err());
        }
    }

    #[test]
    fn native_scale_preserves_legacy_pixel_sizes() {
        for scale in (50..=200).step_by(5) {
            let layout = Video {
                scale,
                ..Video::default()
            }
            .layout()
            .unwrap();
            let legacy = |n: u32| ((n * u32::from(scale) + 400) / 800 * 8) as u16;
            assert_eq!(
                (layout.render_width, layout.render_height),
                (legacy(1920), legacy(1776))
            );
        }
        for (scale, render) in [
            (200, (3840, 3552)),
            (250, (4800, 4440)),
            (400, (7680, 7104)),
        ] {
            let layout = Video {
                scale,
                ..Video::default()
            }
            .layout()
            .unwrap();
            let encoded = layout.hello().unwrap();
            assert_eq!((layout.render_width, layout.render_height), render);
            assert_eq!((encoded.width, encoded.height), (7680, 3552));
        }
    }
}
