use super::{AadtProfile, Pose, bytes, ensure, floats, packet};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::{
    borrow::Cow,
    io::{self, Read, Write},
    sync::OnceLock,
};

pub const AUX_BYTES: usize = 1920 * 888 * 2;
pub const MAX_AUX: usize = 4 * 1024 * 1024;
pub const MAX_HEVC: usize = 8 * 1024 * 1024;
const OPENXR_ROTATION: u32 = 1 << 3;
const PERIPHERAL_VRS: u32 = 1 << 4;

fn compress(plane: &[u8]) -> io::Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(plane)?;
    z.finish()
}

fn opaque_plane() -> &'static [u8] {
    static OPAQUE: OnceLock<Vec<u8>> = OnceLock::new();
    OPAQUE.get_or_init(|| [255, 0].repeat(AUX_BYTES / 2))
}

/// Skip the full comparison only for the immutable canonical plane. Any
/// borrowed foreign buffer, owned mask or depth update still compares all bytes.
fn auxiliary(plane: &[u8]) -> io::Result<Cow<'static, [u8]>> {
    static WIRE: OnceLock<Vec<u8>> = OnceLock::new();
    let opaque = opaque_plane();
    if std::ptr::eq(plane, opaque) || plane == opaque {
        if let Some(bytes) = WIRE.get() {
            return Ok(Cow::Borrowed(bytes));
        }
        let encoded = compress(plane)?;
        return Ok(Cow::Borrowed(WIRE.get_or_init(|| encoded)));
    }
    Ok(Cow::Owned(compress(plane)?))
}

#[derive(Debug, PartialEq)]
pub struct Frame {
    pub id: u64,
    pub pose: Pose,
    pub pc_us: u32,
    pub encode_us: u32,
    pub focus_ns: u64,
    pub focus: [[u32; 2]; 2],
    pub opacity: u32,
    /// Bit 0: live depth, bit 1: uniform projection, bit 2: focus box.
    pub flags: u32,
    pub aux: Cow<'static, [u8]>,
    pub hevc: Vec<u8>,
}

impl Frame {
    /// The immutable RG8 plane used by opaque direct-mode video. Never
    /// references the shared slot. Mutation requires a private copy.
    pub fn opaque_aux() -> Cow<'static, [u8]> {
        Cow::Borrowed(opaque_plane())
    }

    fn validate_metadata(&self, profile: Option<AadtProfile>) -> io::Result<()> {
        self.pose.validate()?;
        ensure(
            (1..=i64::MAX as u64).contains(&self.id)
                && self.focus_ns <= i64::MAX as u64
                && self.pc_us <= i32::MAX as u32
                && self.encode_us <= i32::MAX as u32
                && self.opacity <= 256
                && self.flags <= 7
                && (self.flags & 2 == 0 || self.focus_ns == 0),
            "invalid FRM9 metadata",
        )?;
        for [x, y] in self.focus {
            ensure(
                if let Some(p) = profile {
                    p.valid_focus([x, y])
                } else {
                    x <= 2880 && y <= 2664 && x % 36 == 0 && y % 36 == 0
                },
                "invalid packed focus",
            )?;
        }
        Ok(())
    }

    fn validate_payload(&self, profile: Option<AadtProfile>) -> io::Result<()> {
        if let Some(profile) = profile {
            ensure(
                self.aux.len() == AUX_BYTES && self.flags == 0,
                "unexpected VID4 plane or flags",
            )?;
            super::legend::pair_is_idr(&self.hevc, profile.codec)?;
            return Ok(());
        }
        ensure(self.aux.len() == AUX_BYTES, "invalid RG8 plane length")?;
        let nal = self
            .hevc
            .strip_prefix(&[0, 0, 0, 1])
            .or_else(|| self.hevc.strip_prefix(&[0, 0, 1]));
        ensure(
            self.hevc.len() <= MAX_HEVC
                && nal.is_some_and(|n| n.len() >= 2 && n[0] & 128 == 0 && n[1] & 7 != 0),
            "expected Annex B HEVC",
        )
    }

    /// Send the metadata, one zlib stream and a matching HEVC access unit.
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        self.write_with_rotation(out, false)
    }

    /// PSP4 through PSP7 accept bit 3. Set it at send time so changing the
    /// renderer does not change the driver frame or require a new keyframe.
    pub fn write_with_rotation(
        &self,
        out: &mut impl Write,
        openxr_rotation: bool,
    ) -> io::Result<()> {
        self.write_profile(out, if openxr_rotation { OPENXR_ROTATION } else { 0 }, None)
    }
    pub fn write_legend(&self, out: &mut impl Write) -> io::Result<()> {
        self.write_aadt(out, AadtProfile::LEGEND_PLUS, false)
    }
    /// PSPY/Z only. Prefix a complete FRM9 with the same left length as the
    /// trailing VID4 split. A failure after publishing the prefix ends this TCP
    /// stream; no other record may be interleaved in a pair.
    pub fn write_pipelined(
        &self,
        out: &mut impl Write,
        profile: AadtProfile,
        vrs_supported: bool,
    ) -> io::Result<()> {
        let (left, _) = super::legend::split_pair(&self.hevc)?;
        let mut prefix = *b"XSP1\0\0\0\0";
        prefix[4..].copy_from_slice(&(left.len() as u32).to_be_bytes());
        out.write_all(&prefix)?;
        self.write_aadt(out, profile, vrs_supported)
    }

    /// Use peripheral VRS on every frame negotiated with XRV1 or XRD1.
    pub fn write_aadt(
        &self,
        out: &mut impl Write,
        profile: AadtProfile,
        vrs_supported: bool,
    ) -> io::Result<()> {
        let controls = OPENXR_ROTATION | if vrs_supported { PERIPHERAL_VRS } else { 0 };
        self.write_profile(out, controls, Some(profile))
    }
    fn write_profile(
        &self,
        out: &mut impl Write,
        controls: u32,
        profile: Option<AadtProfile>,
    ) -> io::Result<()> {
        self.validate_metadata(profile)?;
        self.validate_payload(profile)?;
        let compressed = auxiliary(&self.aux)?;
        ensure(compressed.len() <= MAX_AUX, "oversized zlib payload")?;
        let mut h = [0u8; 124];
        h[..4].copy_from_slice(b"FRM9");
        for (start, n) in [
            (4, self.id),
            (12, self.pose.id),
            (20, self.pose.sample_ns),
            (72, self.focus_ns),
        ] {
            h[start..start + 8].copy_from_slice(&n.to_be_bytes());
        }
        for (slot, v) in h[32..64]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.pose.values)
        {
            slot.copy_from_slice(&v.to_be_bytes());
        }
        // 100..116 remains zero: this profile has no desktop geometry.
        let [[lx, ly], [rx, ry]] = self.focus;
        for (start, n) in [
            (28, self.hevc.len() as u32),
            (64, self.pc_us),
            (68, self.encode_us),
            (80, lx),
            (84, ly),
            (88, rx),
            (92, ry),
            (96, self.opacity),
            (116, self.flags | controls),
            (120, compressed.len() as u32),
        ] {
            h[start..start + 4].copy_from_slice(&n.to_be_bytes());
        }
        out.write_all(&h)?;
        out.write_all(&compressed)?;
        out.write_all(&self.hevc)
    }

    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        Self::read_profile(input, None, false).map(|(frame, _)| frame)
    }
    pub fn read_legend(input: &mut impl Read) -> io::Result<Self> {
        Self::read_aadt(input, AadtProfile::LEGEND_PLUS, false).map(|(frame, _)| frame)
    }
    /// Validate focus against the negotiated VID4 reference, even on reconnect.
    pub fn read_aadt(
        input: &mut impl Read,
        profile: AadtProfile,
        vrs_supported: bool,
    ) -> io::Result<(Self, bool)> {
        Self::read_profile(input, Some(profile), vrs_supported)
    }
    fn read_profile(
        input: &mut impl Read,
        profile: Option<AadtProfile>,
        vrs_supported: bool,
    ) -> io::Result<(Self, bool)> {
        let h = packet::<124>(input, b"FRM9")?;
        let u32_at = |i| u32::from_be_bytes(bytes(&h, i));
        let u64_at = |i| u64::from_be_bytes(bytes(&h, i));
        let video_len = u32_at(28) as usize;
        let aux_len = u32_at(120) as usize;
        ensure(
            (5..=MAX_HEVC).contains(&video_len) && (1..=MAX_AUX).contains(&aux_len),
            "invalid FRM9 payload lengths",
        )?;
        ensure(h[100..116] == [0; 16], "unsupported desktop plane")?;
        let mut frame = Self {
            id: u64_at(4),
            pose: Pose {
                id: u64_at(12),
                sample_ns: u64_at(20),
                values: floats(&h, 32),
            },
            pc_us: u32_at(64),
            encode_us: u32_at(68),
            focus_ns: u64_at(72),
            focus: [[u32_at(80), u32_at(84)], [u32_at(88), u32_at(92)]],
            opacity: u32_at(96),
            flags: u32_at(116),
            aux: Cow::default(),
            hevc: Vec::new(),
        };
        let vrs = frame.flags & PERIPHERAL_VRS != 0;
        if profile.is_some() {
            ensure(
                frame.flags == OPENXR_ROTATION
                    || (vrs_supported && frame.flags == (OPENXR_ROTATION | PERIPHERAL_VRS)),
                "unsupported VID4 renderer controls",
            )?;
            frame.flags = 0;
        }
        frame.validate_metadata(profile)?;
        let mut compressed = vec![0; aux_len];
        input.read_exact(&mut compressed)?;
        // One extra output byte detects expansion past the agreed image size.
        let mut plane = vec![0; AUX_BYTES + 1];
        let mut z = Decompress::new(true);
        let status = z
            .decompress(&compressed, &mut plane, FlushDecompress::Finish)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        ensure(
            status == Status::StreamEnd
                && z.total_in() == aux_len as u64
                && z.total_out() == AUX_BYTES as u64,
            "incomplete or oversized RG8 plane",
        )?;
        plane.truncate(AUX_BYTES);
        frame.aux = plane.into();
        frame.hevc.resize(video_len, 0);
        input.read_exact(&mut frame.hevc)?;
        frame.validate_payload(profile)?;
        Ok((frame, vrs))
    }
}
