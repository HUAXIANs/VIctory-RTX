//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content and by the translator
//! (the BLAKE3 of its sources) and its settings, so a changed translator
//! never serves an old translation. Entries go through
//! `victory-pipeline`'s content-addressed cache, which writes them
//! atomically; an entry that does not read back is translated again.
//!
//! The entry is our own encoding of [`HostShader`]: a field added to it
//! must be added to `encode` and `decode` too (entries of older builds
//! are ignored anyway).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use victory_pipeline::{Cache, Converter};
use victory_shader::emit::{HostShader, StaticSampler, UserData};
use victory_shader::resource::RootIndexedView;
use victory_shader::{HwStage, RootType};

static CACHE: OnceLock<Cache> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Keeps translated shaders in `dir` from now on.
pub fn use_shader_cache(dir: PathBuf) {
    match Cache::open(dir) {
        Ok(cache) => {
            let _ = CACHE.set(cache);
        }
        Err(e) => tracing::warn!(error = %e, "no shader cache"),
    }
}

/// Shaders found in the cache and translated since the start.
pub(crate) fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// What identifies a translation beside its container: the translator
/// (the BLAKE3 of its sources, `build.rs`), the settings it runs with, and
/// what it was told of the host. Not our executable: a rebuild of anything
/// else used to translate every shader again.
fn build() -> [u8; 32] {
    // The view heap's null slot differs by host GPU: a translation cached
    // without the clamp must not be served (`host_settings` below).
    crate::descriptor::host::probe_view_limit();
    static FIXED: OnceLock<Vec<u8>> = OnceLock::new();
    let fixed = FIXED.get_or_init(|| {
        let limit = victory_shader::emit::loop_limit();
        if limit != victory_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::warn!(
                limit,
                "VICTORY_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        // One bump for the unified RTX 5070 Ti + Scarlett/Yaekai translator
        // (paired form, halves, NaN guard, d16 bits, early depth, portable twins):
        // the entry gained `half_views` and `table_reads`, so old entries are ignored.
        let mut bytes = b"victory shader cache key rtx5070ti-fox 1\0".to_vec();
        bytes.extend_from_slice(env!("VICTORY_TRANSLATOR").as_bytes());
        // Every `VICTORY_*` switch the translator reads, by its own list
        // (`victory_shader::emit::switch_fingerprint`): a switch that changes the
        // output keys its translations apart without being named below.
        bytes.extend_from_slice(&victory_shader::emit::switch_fingerprint());
        bytes.extend_from_slice(&limit.to_le_bytes());
        // Which group barriers wait is part of the translation too.
        bytes.push(victory_shader::emit::group_sync());
        // So are the switches that pick the form of a wave64 program:
        // without them here a run with `VICTORY_WAVE_WIDE=0` was
        // served the translations an earlier run of the same
        // executable had cached with the switch unset.
        for name in [
            "VICTORY_WAVE_WIDE",
            "VICTORY_WAVE_DEEP_SKIPS",
            "VICTORY_WAVE_OWN_BITS",
            "VICTORY_WAVE_LOCAL",
            "VICTORY_F16_NEAREST",
            "VICTORY_HELPER_OWN",
            "VICTORY_FIRSTLANE_OWN",
            "VICTORY_FIRST_HALF",
            "VICTORY_STRICT_JOINS",
            "VICTORY_MESH_OUTPUT_STRICT",
            "VICTORY_BVH_FENCES",
            "VICTORY_BVH_BOUNDS",
        ] {
            bytes.extend_from_slice(name.as_bytes());
            bytes.push(b'=');
            if let Some(value) = std::env::var_os(name) {
                bytes.extend_from_slice(value.as_encoded_bytes());
            }
            bytes.push(0);
        }
        // And which clean-up passes ran over the translated code.
        bytes.extend_from_slice(&victory_shader::emit::shader_opt().to_le_bytes());
        bytes
    });
    let mut hash = blake3::Hasher::new();
    hash.update(fixed);
    for value in victory_shader::emit::host_settings() {
        hash.update(&value.to_le_bytes());
    }
    *hash.finalize().as_bytes()
}

/// What tells one set of translations from another ([`build`]).
pub(crate) fn translation() -> [u8; 32] {
    build()
}

/// Puts the translation of `container` into the cache before any title asks
/// for it (`victory shaders`): whether it was there already, or why it does
/// not translate. The host is opened first, as a run does: what the card
/// can do decides the form of some programs.
pub fn precompile(container: &[u8]) -> Result<bool, String> {
    let _ = crate::host::host();
    let misses = MISSES.load(Ordering::Relaxed);
    host_shader(container)?;
    // (Counts other threads' misses too: the caller only adds them up.)
    Ok(MISSES.load(Ordering::Relaxed) == misses)
}

/// The translation of a console shader container, from the cache when
/// there is one.
pub(crate) fn host_shader(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| victory_shader::emit::translate(c).map_err(|e| e.to_string());
    match CACHE.get() {
        Some(cache) => cached(cache, &build(), container, translate),
        None => translate(container),
    }
}

/// Whether mesh pipelines link their MS and optional PS stages to strip unused vertex
/// outputs (and unread pixel inputs) before PSO creation (`VICTORY_LINK_MESH=0`: off).
fn link_mesh_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_LINK_MESH").is_none_or(|v| v != "0"))
}

const LINKED_MAGIC: &[u8; 4] = b"VLM1";

fn encode_linked(ms: &HostShader, ps: Option<&HostShader>) -> Vec<u8> {
    let mut out = LINKED_MAGIC.to_vec();
    let ms_bytes = encode(ms);
    out.extend((ms_bytes.len() as u32).to_le_bytes());
    out.extend(&ms_bytes);
    match ps {
        Some(p) => {
            out.push(1);
            let ps_bytes = encode(p);
            out.extend((ps_bytes.len() as u32).to_le_bytes());
            out.extend(&ps_bytes);
        }
        None => out.push(0),
    }
    out
}

fn decode_linked(bytes: &[u8]) -> Option<(HostShader, Option<HostShader>)> {
    if bytes.get(..4)? != LINKED_MAGIC {
        return None;
    }
    let mut rest = &bytes[4..];
    let take_u32 = |s: &mut &[u8]| -> Option<u32> {
        let (h, t) = s.split_at_checked(4)?;
        *s = t;
        Some(u32::from_le_bytes(h.try_into().ok()?))
    };
    let ms_len = take_u32(&mut rest)? as usize;
    let (ms_bytes, after_ms) = rest.split_at_checked(ms_len)?;
    rest = after_ms;
    let ms = decode(ms_bytes)?;
    let (&has_ps, after_flag) = rest.split_first()?;
    rest = after_flag;
    let ps = match has_ps {
        0 => None,
        1 => {
            let ps_len = take_u32(&mut rest)? as usize;
            let (ps_bytes, tail) = rest.split_at_checked(ps_len)?;
            rest = tail;
            Some(decode(ps_bytes)?)
        }
        _ => return None,
    };
    rest.is_empty().then_some((ms, ps))
}

/// Returns linked `(ms, ps)` DXIL for a mesh pipeline when unused vertex outputs can be
/// stripped (or `None` when nothing can be pruned or linking is disabled). Cached on disk
/// alongside regular shader translations.
pub(crate) fn linked_mesh(
    ms_container: &[u8],
    ms: &HostShader,
    ps: Option<(&[u8], &HostShader)>,
) -> Option<(HostShader, Option<HostShader>)> {
    if !link_mesh_on() {
        return None;
    }
    // Fast header-only check: skips disk cache and re-translation when no outputs are dead.
    let _ = victory_shader::emit::link_mesh_needs(ms, ps.map(|(_, p)| p)).ok()??;

    let run = || victory_shader::emit::link_mesh_pipeline(ms_container, ms, ps).ok().flatten();
    let Some(cache) = CACHE.get() else {
        return run();
    };

    // Content-addressed key: translator build fingerprint + MS hash + optional PS hash.
    let mut key = Vec::with_capacity(32 + 4 + 32 + 32);
    key.extend_from_slice(&build());
    key.extend_from_slice(LINKED_MAGIC);
    key.extend_from_slice(blake3::hash(ms_container).as_bytes());
    if let Some((ps_c, _)) = ps {
        key.extend_from_slice(blake3::hash(ps_c).as_bytes());
    }

    struct LinkConvert<'a> {
        ms_container: &'a [u8],
        ms: &'a HostShader,
        ps: Option<(&'a [u8], &'a HostShader)>,
        made: std::sync::Mutex<Option<Option<(HostShader, Option<HostShader>)>>>,
    }
    impl Converter for LinkConvert<'_> {
        fn id(&self) -> &'static str {
            "linked-mesh.dxil"
        }
        fn version(&self) -> u32 {
            1
        }
        fn convert(&self, _input: &[u8]) -> anyhow::Result<Vec<u8>> {
            let linked = victory_shader::emit::link_mesh_pipeline(self.ms_container, self.ms, self.ps)
                .map_err(|e| anyhow::Error::msg(e.to_string()))?;
            let bytes = match &linked {
                Some((lms, lps)) => encode_linked(lms, lps.as_ref()),
                None => b"VLM0".to_vec(),
            };
            *self.made.lock().unwrap_or_else(|e| e.into_inner()) = Some(linked);
            Ok(bytes)
        }
    }

    let converter = LinkConvert {
        ms_container,
        ms,
        ps,
        made: std::sync::Mutex::new(None),
    };
    let take_made = || converter.made.lock().unwrap_or_else(|e| e.into_inner()).take();
    for _ in 0..2 {
        let path = match cache.get_or_convert(&converter, &key) {
            Ok(path) => path,
            Err(_) => {
                if let Some(res) = take_made() {
                    return res;
                }
                return run();
            }
        };
        if let Some(res) = take_made() {
            return res;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            if bytes == b"VLM0" {
                return None;
            }
            if let Some(pair) = decode_linked(&bytes) {
                return Some(pair);
            }
        }
        let _ = std::fs::remove_file(&path);
    }
    run()
}

/// The cache entry's converter: the build and the container in, the
/// encoded translation out. `ran` tells a miss from a hit; `made` keeps
/// a miss's translation so the entry just written is not read back (#2055).
struct Translate<F> {
    translate: F,
    ran: AtomicBool,
    made: std::sync::Mutex<Option<HostShader>>,
}

impl<F: Fn(&[u8]) -> Result<HostShader, String> + Send + Sync> Converter for Translate<F> {
    fn id(&self) -> &'static str {
        "shader.dxil"
    }
    fn version(&self) -> u32 {
        // The build fingerprint in the input does the versioning.
        1
    }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let shader = (self.translate)(&input[32..]).map_err(anyhow::Error::msg)?;
        let bytes = encode(&shader);
        *self.made.lock().unwrap_or_else(|e| e.into_inner()) = Some(shader);
        Ok(bytes)
    }
}

fn cached(
    cache: &Cache,
    build: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    let input = [&build[..], container].concat();
    let converter = Translate {
        translate,
        ran: AtomicBool::new(false),
        made: std::sync::Mutex::new(None),
    };
    let take_made = || {
        converter
            .made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    };
    for _ in 0..2 {
        let path = match cache.get_or_convert(&converter, &input) {
            Ok(path) => path,
            Err(e) => {
                if let Some(shader) = take_made() {
                    MISSES.fetch_add(1, Ordering::Relaxed);
                    return Ok(shader);
                }
                return Err(format!("{e:#}"));
            }
        };
        if let Some(shader) = take_made() {
            MISSES.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(path = %path.display(), "shader translated and cached");
            return Ok(shader);
        }
        if let Some(shader) = std::fs::read(&path).ok().and_then(|b| decode(&b)) {
            let (counter, what) = if converter.ran.load(Ordering::Relaxed) {
                (&MISSES, "translated and cached")
            } else {
                (&HITS, "from the cache")
            };
            counter.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(path = %path.display(), "shader {what}");
            return Ok(shader);
        }
        tracing::debug!(path = %path.display(), "unreadable shader cache entry; translating again");
        let _ = std::fs::remove_file(&path);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    match take_made() {
        Some(shader) => Ok(shader),
        None => (converter.translate)(container),
    }
}

const MAGIC: &[u8; 4] = b"VSH1";
const STAGES: [HwStage; 8] = [
    HwStage::Ls,
    HwStage::Hs,
    HwStage::Es,
    HwStage::Gs,
    HwStage::Vs,
    HwStage::Ps,
    HwStage::Ms,
    HwStage::Cs,
];

fn root_code(r: RootType) -> u32 {
    match r {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(x) => 6 + x,
    }
}

fn root_type(code: u32) -> RootType {
    match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        x => RootType::Other(x - 6),
    }
}

/// Little-endian words and length-prefixed lists.
fn encode(s: &HostShader) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u32;
    word(&mut out, stage);
    word(&mut out, s.dxil.len() as u32);
    out.extend(&s.dxil);
    word(&mut out, s.user_data.len() as u32);
    for u in &s.user_data {
        for v in [u.index, u32::from(u.slot), root_code(u.root), u.dword] {
            word(&mut out, v);
        }
    }
    word(&mut out, s.samplers.len() as u32);
    for sampler in &s.samplers {
        for &v in sampler {
            word(&mut out, v);
        }
    }
    word(&mut out, s.static_samplers.len() as u32);
    for t in &s.static_samplers {
        let [u, v, w] = t.address;
        let words = [
            t.filter,
            u,
            v,
            w,
            t.mip_lod_bias.to_bits(),
            t.max_anisotropy,
            t.comparison,
            t.border,
            t.min_lod.to_bits(),
            t.max_lod.to_bits(),
        ];
        for v in words {
            word(&mut out, v);
        }
    }
    for slots in [&s.root_cbvs, &s.root_srvs, &s.root_uavs] {
        word(&mut out, slots.len() as u32);
        out.extend(slots);
    }
    word(&mut out, s.root_indexed_views.len() as u32);
    for view in &s.root_indexed_views {
        for value in [
            u32::from(view.table_slot),
            u32::from(view.constant_slot),
            view.constant_dword,
            view.byte_offset,
            u32::from(view.shift),
        ] {
            word(&mut out, value);
        }
    }
    // (fxceless #927, portB) The table places the shader moves halves through.
    word(&mut out, s.half_views.len() as u32);
    for &(slot, dword) in &s.half_views {
        word(&mut out, u32::from(slot));
        word(&mut out, dword);
    }
    // (Fox T, `VICTORY_TABLE_NAMED_ONLY`) The table descriptors the code reads; u32::MAX: not known.
    match &s.table_reads {
        None => word(&mut out, u32::MAX),
        Some(reads) => {
            word(&mut out, reads.len() as u32);
            for &(slot, k) in reads {
                word(&mut out, u32::from(slot));
                word(&mut out, k);
            }
        }
    }
    out
}

fn decode(bytes: &[u8]) -> Option<HostShader> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(n)?;
            self.0 = rest;
            Some(head)
        }
        fn word(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn list(&mut self) -> Option<Vec<u8>> {
            let n = self.word()? as usize;
            Some(self.take(n)?.to_vec())
        }
    }
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return None;
    }
    let stage = *STAGES.get(r.word()? as usize)?;
    let dxil = r.list()?;
    let n = r.word()? as usize;
    let mut user_data = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        user_data.push(UserData {
            index: r.word()?,
            slot: u8::try_from(r.word()?).ok()?,
            root: root_type(r.word()?),
            dword: r.word()?,
        });
    }
    let n = r.word()? as usize;
    let mut samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        samplers.push([r.word()?, r.word()?, r.word()?, r.word()?]);
    }
    let n = r.word()? as usize;
    let mut static_samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        static_samplers.push(StaticSampler {
            filter: r.word()?,
            address: [r.word()?, r.word()?, r.word()?],
            mip_lod_bias: f32::from_bits(r.word()?),
            max_anisotropy: r.word()?,
            comparison: r.word()?,
            border: r.word()?,
            min_lod: f32::from_bits(r.word()?),
            max_lod: f32::from_bits(r.word()?),
        });
    }
    let root_cbvs = r.list()?;
    let root_srvs = r.list()?;
    let root_uavs = r.list()?;
    let n = r.word()? as usize;
    let mut root_indexed_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        root_indexed_views.push(RootIndexedView {
            table_slot: u8::try_from(r.word()?).ok()?,
            constant_slot: u8::try_from(r.word()?).ok()?,
            constant_dword: r.word()?,
            byte_offset: r.word()?,
            shift: u8::try_from(r.word()?).ok().filter(|&s| s < 32)?,
        });
    }
    let n = r.word()? as usize;
    let mut half_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        half_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    let n = r.word()?;
    let table_reads = if n == u32::MAX {
        None
    } else {
        let mut reads = Vec::with_capacity((n as usize).min(1024));
        for _ in 0..n {
            reads.push((u8::try_from(r.word()?).ok()?, r.word()?));
        }
        Some(reads)
    };
    r.0.is_empty().then_some(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        root_indexed_views,
        half_views,
        table_reads,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shader() -> HostShader {
        HostShader {
            stage: HwStage::Ps,
            dxil: b"DXBC and the rest".to_vec(),
            user_data: vec![UserData {
                index: 8,
                slot: 1,
                root: RootType::Table,
                dword: 0,
            }],
            samplers: vec![[0x400, 0xc0_0000, 0x18f0_0000, 0]],
            static_samplers: vec![StaticSampler::from_words([
                0x400,
                0xc0_0000,
                0x18f0_0000,
                0,
            ])],
            root_cbvs: vec![2],
            root_srvs: vec![0, 3],
            root_uavs: vec![1],
            root_indexed_views: vec![RootIndexedView {
                table_slot: 1,
                constant_slot: 2,
                constant_dword: 3,
                byte_offset: 32,
                shift: 5,
            }],
            half_views: vec![(0, 8), (4, 0)],
            table_reads: Some(vec![(1, 0), (1, 3), (2, u32::MAX)]),
        }
    }

    #[test]
    fn a_translation_is_made_once_when_its_entry_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("cache");
        let cache = Cache::open(&root).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::write(&root, b"not a folder").unwrap();
        let runs = AtomicU64::new(0);
        let translate = |_: &[u8]| {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok(shader())
        };
        assert_eq!(
            cached(&cache, &[7; 32], b"a container", translate),
            Ok(shader())
        );
        assert_eq!(runs.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn translations_come_back_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        let build = [7u8; 32];
        let container = b"a console container".as_slice();
        let runs = AtomicU64::new(0);
        let translate = |_: &[u8]| {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok(shader())
        };
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 1, "the second came from disk");

        // Another build translates again.
        assert_eq!(cached(&cache, &[8; 32], container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 2);

        // A damaged entry is a miss, translated and stored again.
        for e in walk(dir.path()) {
            std::fs::write(e, b"VSH1 broken").unwrap();
        }
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 3);
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 3);

        // Failures are not stored.
        let fail = |_: &[u8]| Err::<HostShader, _>("unsupported".to_owned());
        assert!(cached(&cache, &build, b"other", fail).is_err());
    }

    fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                files.extend(walk(&e.path()));
            } else {
                files.push(e.path());
            }
        }
        files
    }

    #[test]
    fn entries_round_trip_and_reject_damage() {
        let bytes = encode(&shader());
        assert_eq!(decode(&bytes), Some(shader()));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(&[bytes.as_slice(), &[0]].concat()), None);
        assert_eq!(decode(b"VSH0"), None);
    }
}
