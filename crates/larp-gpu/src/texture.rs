//! Host copies of the title's textures beside the statements that fill
//! them (`crate::texevents`, `crate::mips`): what the host GPU writes into
//! them by a copy or resolve ([`host_written`]), the copy that brings a
//! view the title placed in another format up to date with the texture the
//! host writes in its memory ([`alias`]), and the detiling the statements
//! use ([`detile_into`]).
//!
//! A texture the title fills gets its bytes only at a statement of the
//! title's or a copy on the card; until the first, its host copy holds
//! zeros. Nothing reads title memory at a use. Diagnostics count a use of
//! such a texture that neither has reached ([`used`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::{HostList, host};
use crate::object::This;

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

/// `LARP_ALIAS_DIRECT` (default on; set `0` to disable): copy compatible
/// aliased textures directly GPU-to-GPU via `CopyResource` instead of staging
/// through an intermediate buffer (half the VRAM bandwidth, zero staging
/// allocation, zero staging barriers).
fn alias_direct_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !std::env::var("LARP_ALIAS_DIRECT")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false"));
        tracing::info!(on, "alias copies: direct texture-to-texture CopyResource (LARP_ALIAS_DIRECT)");
        on
    })
}

/// Counts of direct vs staged alias copies for diagnostics.
static ALIAS_DIRECT_HITS: AtomicU64 = AtomicU64::new(0);
static ALIAS_STAGED_HITS: AtomicU64 = AtomicU64::new(0);

/// Returns a typeless format-family tag for DXGI formats that D3D12 allows
/// direct `CopyResource` between (same family => bit-compatible direct copy).
fn dxgi_typeless_family(f: DXGI_FORMAT) -> Option<u8> {
    match f {
        DXGI_FORMAT_R32G32B32A32_TYPELESS
        | DXGI_FORMAT_R32G32B32A32_FLOAT
        | DXGI_FORMAT_R32G32B32A32_UINT
        | DXGI_FORMAT_R32G32B32A32_SINT => Some(1),
        DXGI_FORMAT_R32G32B32_TYPELESS
        | DXGI_FORMAT_R32G32B32_FLOAT
        | DXGI_FORMAT_R32G32B32_UINT
        | DXGI_FORMAT_R32G32B32_SINT => Some(2),
        DXGI_FORMAT_R16G16B16A16_TYPELESS
        | DXGI_FORMAT_R16G16B16A16_FLOAT
        | DXGI_FORMAT_R16G16B16A16_UNORM
        | DXGI_FORMAT_R16G16B16A16_UINT
        | DXGI_FORMAT_R16G16B16A16_SNORM
        | DXGI_FORMAT_R16G16B16A16_SINT => Some(3),
        DXGI_FORMAT_R32G32_TYPELESS
        | DXGI_FORMAT_R32G32_FLOAT
        | DXGI_FORMAT_R32G32_UINT
        | DXGI_FORMAT_R32G32_SINT => Some(4),
        DXGI_FORMAT_R10G10B10A2_TYPELESS
        | DXGI_FORMAT_R10G10B10A2_UNORM
        | DXGI_FORMAT_R10G10B10A2_UINT => Some(5),
        DXGI_FORMAT_R8G8B8A8_TYPELESS
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        | DXGI_FORMAT_R8G8B8A8_UINT
        | DXGI_FORMAT_R8G8B8A8_SNORM
        | DXGI_FORMAT_R8G8B8A8_SINT => Some(6),
        DXGI_FORMAT_R16G16_TYPELESS
        | DXGI_FORMAT_R16G16_FLOAT
        | DXGI_FORMAT_R16G16_UNORM
        | DXGI_FORMAT_R16G16_UINT
        | DXGI_FORMAT_R16G16_SNORM
        | DXGI_FORMAT_R16G16_SINT => Some(7),
        DXGI_FORMAT_R32_TYPELESS
        | DXGI_FORMAT_D32_FLOAT
        | DXGI_FORMAT_R32_FLOAT
        | DXGI_FORMAT_R32_UINT
        | DXGI_FORMAT_R32_SINT => Some(8),
        DXGI_FORMAT_R8G8_TYPELESS
        | DXGI_FORMAT_R8G8_UNORM
        | DXGI_FORMAT_R8G8_UINT
        | DXGI_FORMAT_R8G8_SNORM
        | DXGI_FORMAT_R8G8_SINT => Some(9),
        DXGI_FORMAT_R16_TYPELESS
        | DXGI_FORMAT_R16_FLOAT
        | DXGI_FORMAT_D16_UNORM
        | DXGI_FORMAT_R16_UNORM
        | DXGI_FORMAT_R16_UINT
        | DXGI_FORMAT_R16_SNORM
        | DXGI_FORMAT_R16_SINT => Some(10),
        DXGI_FORMAT_R8_TYPELESS
        | DXGI_FORMAT_R8_UNORM
        | DXGI_FORMAT_R8_UINT
        | DXGI_FORMAT_R8_SNORM
        | DXGI_FORMAT_R8_SINT => Some(11),
        DXGI_FORMAT_B8G8R8A8_TYPELESS
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => Some(12),
        DXGI_FORMAT_BC1_TYPELESS | DXGI_FORMAT_BC1_UNORM | DXGI_FORMAT_BC1_UNORM_SRGB => Some(13),
        DXGI_FORMAT_BC2_TYPELESS | DXGI_FORMAT_BC2_UNORM | DXGI_FORMAT_BC2_UNORM_SRGB => Some(14),
        DXGI_FORMAT_BC3_TYPELESS | DXGI_FORMAT_BC3_UNORM | DXGI_FORMAT_BC3_UNORM_SRGB => Some(15),
        DXGI_FORMAT_BC4_TYPELESS | DXGI_FORMAT_BC4_UNORM | DXGI_FORMAT_BC4_SNORM => Some(16),
        DXGI_FORMAT_BC5_TYPELESS | DXGI_FORMAT_BC5_UNORM | DXGI_FORMAT_BC5_SNORM => Some(17),
        DXGI_FORMAT_BC6H_TYPELESS | DXGI_FORMAT_BC6H_UF16 | DXGI_FORMAT_BC6H_SF16 => Some(18),
        DXGI_FORMAT_BC7_TYPELESS | DXGI_FORMAT_BC7_UNORM | DXGI_FORMAT_BC7_UNORM_SRGB => Some(19),
        _ => None,
    }
}

/// Whether `from` and `to` can be copied directly via `CopyResource` in D3D12.
fn direct_copy_compatible(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    a.Dimension == b.Dimension
        && a.Width == b.Width
        && a.Height == b.Height
        && a.DepthOrArraySize == b.DepthOrArraySize
        && a.MipLevels == b.MipLevels
        && a.SampleDesc.Count == b.SampleDesc.Count
        && a.SampleDesc.Quality == b.SampleDesc.Quality
        && (a.Format == b.Format
            || dxgi_typeless_family(a.Format)
                .is_some_and(|fa| dxgi_typeless_family(b.Format) == Some(fa)))
}

enum AliasPlan {
    /// Direct GPU-to-GPU `CopyResource(to, from)` (same dimensions & typeless family).
    Direct,
    /// Staged copy through a device-local buffer for cross-family format casts.
    Through(Through),
}

/// The buffer a texture the host writes is copied through into the texture
/// of a view the title placed in its memory in another format
/// ([`alias`]): every level of every layer as each of the two formats lays
/// it out for a copy (the same bytes: the texels are as wide), the written
/// texture's layout first.
struct Through {
    buffer: ID3D12Resource,
    parts: Vec<(
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    )>,
}

/// The most subresources [`alias`] stages (nine mips, six layers, two planes).
const ALIAS_PARTS: u32 = 108;

fn alias_parts(a: [u32; 3], b: [u32; 3]) -> Option<u32> {
    if a != b || a.contains(&0) {
        return None;
    }
    let count = a[0].checked_mul(a[1])?.checked_mul(a[2])?;
    (count <= ALIAS_PARTS).then_some(count)
}

// Equal pitches can hide different block/plane row layouts. Staging
// between such formats would leave parts of the destination undefined.
fn alias_row_layout_matches(a: &[u32], b: &[u32], sizes_a: &[u64], sizes_b: &[u64]) -> bool {
    a.len() == sizes_a.len() && a == b && sizes_a == sizes_b
        && a.iter().all(|&n| n != 0) && sizes_a.iter().all(|&n| n != 0)
}

#[test]
fn nexus_alias_staging_rejects_incompatible_plane_rows() {
    assert!(alias_row_layout_matches(&[4, 2], &[4, 2], &[64, 32], &[64, 32]));
    assert!(!alias_row_layout_matches(&[4, 2], &[4, 1], &[64, 32], &[64, 32]));
    assert!(!alias_row_layout_matches(&[4], &[4], &[64], &[32]));
    assert!(!alias_row_layout_matches(&[0], &[0], &[64], &[64]));
}

// SAFETY: a device-local buffer only lists record copies with.
unsafe impl Send for Through {}
// SAFETY: as above.
unsafe impl Sync for Through {}

/// Plans belong to a source/destination pair, not just the placed view.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AliasKey {
    placed: usize,
    source: usize,
}

// Most resource releases have no alias plan at all. Index both endpoints
// so ordinary texture/buffer destruction does not scan the entire cache.
struct AliasPlans<T> {
    plans: HashMap<AliasKey, T>,
    endpoints: HashMap<usize, Vec<AliasKey>>,
}

impl<T> AliasPlans<T> {
    fn new() -> Self {
        Self { plans: HashMap::new(), endpoints: HashMap::new() }
    }

    fn get(&self, key: &AliasKey) -> Option<&T> {
        self.plans.get(key)
    }

    fn insert(&mut self, key: AliasKey, plan: T) {
        // Called with the cache lock held, only after a miss.
        debug_assert!(!self.plans.contains_key(&key));
        self.plans.insert(key, plan);
        self.endpoints.entry(key.placed).or_default().push(key);
        if key.source != key.placed {
            self.endpoints.entry(key.source).or_default().push(key);
        }
    }

    fn remove_resource(&mut self, resource: usize) -> Vec<T> {
        let Some(keys) = self.endpoints.remove(&resource) else { return Vec::new() };
        let mut retired = Vec::with_capacity(keys.len());
        for key in keys {
            let other = if key.placed == resource { key.source } else { key.placed };
            if other != resource {
                let empty = if let Some(keys) = self.endpoints.get_mut(&other) {
                    keys.retain(|&k| k != key);
                    keys.is_empty()
                } else {
                    false
                };
                if empty {
                    self.endpoints.remove(&other);
                }
            }
            if let Some(plan) = self.plans.remove(&key) {
                retired.push(plan);
            }
        }
        retired
    }
}

static THROUGH: Mutex<Option<AliasPlans<Arc<AliasPlan>>>> = Mutex::new(None);

/// Brings `placed`, the texture of a view the title placed in the memory
/// of `source` in another format (`crate::resource::alias_of`), up to date
/// with what the host wrote to `source`: the texels of every level and
/// layer are copied as they are, through a buffer (the host copies between
/// two formats of one texel width in no other way). Recorded the first time
/// the list reads the view
/// and again whenever the list used `source` in another way since (wrote
/// it).
/// False if the copy cannot be made: the view shows what `placed`'s own
/// host copy holds.
pub(crate) fn alias(list: &HostList, placed: This, source: This) -> bool {
    const COPY_DEST: u32 = 0x400;
    const COPY_SOURCE: u32 = 0x800;
    let (Some(to_copy), Some(from_copy)) = (
        crate::resource::host_copy(placed),
        crate::resource::host_copy(source),
    ) else {
        return false;
    };
    if placed == source || to_copy.texture == from_copy.texture {
        return true;
    }
    let (to, from) = (&to_copy.texture, &from_copy.texture);
    let Some(host) = host() else { return false };
    let key = AliasKey { placed: placed as usize, source: source as usize };
    let plan = {
        let mut map = THROUGH.lock().unwrap_or_else(|e| e.into_inner());
        let map = map.get_or_insert_with(AliasPlans::new);
        match map.get(&key) {
            Some(plan) => plan.clone(),
            None => {
                // SAFETY: live textures.
                let (of_from, of_to) = unsafe { (from.GetDesc(), to.GetDesc()) };
                // CopyResource also requires the same subresource topology.
                if alias_direct_enabled() && from_copy.shape() == to_copy.shape()
                    && direct_copy_compatible(&of_from, &of_to) {
                    tracing::debug!(
                        view = ?placed,
                        texture = ?source,
                        width = of_from.Width,
                        height = of_from.Height,
                        written_as = of_from.Format.0,
                        read_as = of_to.Format.0,
                        "alias copies: using direct CopyResource (LARP_ALIAS_DIRECT)"
                    );
                    let plan = Arc::new(AliasPlan::Direct);
                    map.insert(key, plan.clone());
                    plan
                } else {
                    // A D3D12 subresource index includes the plane after
                    // mip and array slice. A depth/stencil alias must not
                    // silently copy only the first plane.
                    let Some(parts) = alias_parts(from_copy.shape(), to_copy.shape()) else {
                        return false;
                    };
                    // Buffer footprints are not a valid staging path for
                    // multisampled textures.
                    if of_from.SampleDesc.Count != 1 || of_to.SampleDesc.Count != 1 {
                        return false;
                    }
                    let mut rows = [(); 2]
                        .map(|()| vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); parts as usize]);
                    let mut row_counts = [(); 2].map(|()| vec![0u32; parts as usize]);
                    let mut row_sizes = [(); 2].map(|()| vec![0u64; parts as usize]);
                    let mut bytes = [0u64; 2];
                    // SAFETY: plain queries; the out pointers are ours and
                    // hold `parts` layouts each.
                    unsafe {
                        host.device.GetCopyableFootprints(
                            &of_from,
                            0,
                            parts,
                            0,
                            Some(rows[0].as_mut_ptr()),
                            Some(row_counts[0].as_mut_ptr()),
                            Some(row_sizes[0].as_mut_ptr()),
                            Some(&mut bytes[0]),
                        );
                        host.device.GetCopyableFootprints(
                            &of_to,
                            0,
                            parts,
                            0,
                            Some(rows[1].as_mut_ptr()),
                            Some(row_counts[1].as_mut_ptr()),
                            Some(row_sizes[1].as_mut_ptr()),
                            Some(&mut bytes[1]),
                        );
                    }
                    let alike = rows[0].iter().zip(&rows[1]).all(|(a, b)| {
                        let (fa, fb) = (a.Footprint, b.Footprint);
                        a.Offset == b.Offset
                            && (fa.Width, fa.Height, fa.Depth, fa.RowPitch)
                                == (fb.Width, fb.Height, fb.Depth, fb.RowPitch)
                    });
                    if bytes[0] == 0 || bytes[0] == u64::MAX || bytes[0] != bytes[1]
                        || !alike || !alias_row_layout_matches(&row_counts[0], &row_counts[1], &row_sizes[0], &row_sizes[1]) {
                        return false;
                    }
                    let Some(buffer) = host.uav_buffer(crate::hostmem::Pool::Textures, bytes[0]) else {
                        return false;
                    };
                    crate::host::name(&buffer, || {
                        format!(
                            "alias copy {}x{} f{} to f{}",
                            of_from.Width, of_from.Height, of_from.Format.0, of_to.Format.0
                        )
                    });
                    tracing::debug!(
                        view = ?placed,
                        texture = ?source,
                        width = of_from.Width,
                        height = of_from.Height,
                        parts,
                        written_as = of_from.Format.0,
                        read_as = of_to.Format.0,
                        "alias copies: a view placed in the memory of a texture the host writes, in another format, is read from that texture by a copy on the host"
                    );
                    let [of_written, of_read] = rows;
                    let plan = Arc::new(AliasPlan::Through(Through {
                        buffer,
                        parts: of_written.into_iter().zip(of_read).collect(),
                    }));
                    map.insert(key, plan.clone());
                    plan
                }
            }
        }
    };
    // A read of the source by one alias must not consume a pending
    // update of another alias. Track the write generation per destination.
    // Keep the existing state tracking before deciding whether to copy.
    let (written, version) = list.uses_versioned::<true>(source, &from_copy, COPY_SOURCE);
    let dest_version = list.alias_write_version(&to_copy);
    // Use the actual retained host source, not just the title object's
    // address: a re-created copy can have a different identity.
    let source_id = Arc::as_ptr(&from_copy) as usize;
    let placed_id = Arc::as_ptr(&to_copy) as usize;
    let first = list.alias_copy_needed(placed as usize, placed_id, source_id, version, dest_version);
    if !first && !written {
        return true;
    }
    let (_, copied_version) = list.uses_versioned::<true>(placed, &to_copy, COPY_DEST);
    list.alias_copy_recorded(placed_id, source_id, version, copied_version);
    let through = match plan.as_ref() {
        AliasPlan::Direct => {
            ALIAS_DIRECT_HITS.fetch_add(1, Ordering::Relaxed);
            crate::formatviews::add(crate::formatviews::N::Copies, 1);
            #[cfg(feature = "diagnostics")]
            list.note_op(|| format!("direct alias copy of {source:?} into {placed:?}"));
            list.flush_pending_barriers();
            // SAFETY: an open list and live compatible resources (`from` is in
            // GENERIC_READ / COPY_SOURCE, `to` is in COMMON / COPY_DEST).
            unsafe { list.list.CopyResource(to, from) };
            return true;
        }
        AliasPlan::Through(through) => {
            ALIAS_STAGED_HITS.fetch_add(1, Ordering::Relaxed);
            through
        }
    };
    let part = |texture: &ID3D12Resource, index: usize| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: index as u32,
        },
    };
    let rows = |row: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(&through.buffer) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: *row,
        },
    };
    let (common, read, written) = (
        D3D12_RESOURCE_STATE_COMMON,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
        D3D12_RESOURCE_STATE_COPY_DEST,
    );
    crate::formatviews::add(crate::formatviews::N::Copies, 1);
    #[cfg(feature = "diagnostics")]
    list.note_op(|| format!("alias copy of {source:?} into {placed:?}"));
    // The timing run's slowest programs: what this copy moves.
    #[cfg(feature = "diagnostics")]
    if crate::host::timing_run()
        && let Some(key) = crate::copystat::where_wanted("alias copy")
    {
        let side = |t: &ID3D12Resource| {
            // SAFETY: a live resource.
            let d = unsafe { t.GetDesc() };
            format!(
                "{}x{}x{} mips {} f{} {}",
                d.Width,
                d.Height,
                d.DepthOrArraySize,
                d.MipLevels,
                d.Format.0,
                crate::host::heap_kind(t)
            )
        };
        // SAFETY: a live buffer.
        let bytes = unsafe { through.buffer.GetDesc() }.Width;
        crate::copystat::where_note(
            key,
            format!(
                "from {source:?} ({}) through a buffer of {bytes:#x} bytes ({}) into {placed:?} ({}): two texture copies \
                 of {} parts, {}",
                side(from),
                crate::host::heap_kind(&through.buffer),
                side(to),
                through.parts.len(),
                if first { "the list's first read of the view or a changed alias source" } else { "the source was used another way since the last copy" }
            ),
        );
    }
    // The staged path must honor the same pending texture transitions
    // as the direct path before issuing either of its copies.
    list.flush_pending_barriers();
    // SAFETY: an open list and live resources; the buffer is as big as
    // the footprints and rests in the common state between copies.
    unsafe {
        list.list
            .ResourceBarrier(&[crate::host::transition(&through.buffer, common, written)]);
        for (index, (of_written, _)) in through.parts.iter().enumerate() {
            list.list
                .CopyTextureRegion(&rows(of_written), 0, 0, 0, &part(from, index), None);
        }
        list.list
            .ResourceBarrier(&[crate::host::transition(&through.buffer, written, read)]);
        for (index, (_, of_read)) in through.parts.iter().enumerate() {
            list.list
                .CopyTextureRegion(&part(to, index), 0, 0, 0, &rows(of_read), None);
        }
        list.list
            .ResourceBarrier(&[crate::host::transition(&through.buffer, read, common)]);
    }
    list.keep(&through.buffer);
    true
}

/// A host copy or resolve writes `resource`: its contents are on the host,
/// not in title memory, which stays as it was (a flag on the resource,
/// `crate::resource::host_wrote`).
pub(crate) fn host_written(resource: This) {
    let new = crate::resource::note_host_written(resource);
    // Diagnostics: where its title memory is, for placed views
    // the title reads that memory through ([`placed_in_host_written`]).
    if new && let Some((at, desc)) = crate::resource::texture_memory(resource) {
        // SAFETY: 56 bytes in the description's layout.
        let words = unsafe { std::ptr::from_ref(&desc).cast::<[u32; 14]>().read_unaligned() };
        let bytes = crate::resource::placed_bytes(&words).unwrap_or(0);
        if !at.is_null() && bytes > 0 {
            HOST_WRITTEN_AT
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(at as u64, (bytes, words[4], words[6], words[7], words[8], resource as usize));
        }
    }
}

/// The title memory of textures the host copied into, by address: bytes
/// and description words 4, 6, 7 and 8 (width, height, layers and levels,
/// format).
static HOST_WRITTEN_AT: Mutex<std::collections::BTreeMap<u64, (u64, u32, u32, u32, u32, usize)>> =
    Mutex::new(std::collections::BTreeMap::new());

/// A texture the title placed at `address` (description words `desc`) was
/// made: says so (the first 200) if it lies in the memory of a texture the host
/// copied into ([`host_written`]). Its own host copy is not where the copy
/// wrote: the copied texels are on the card in the other texture, and only
/// [`alias`] brings them to this view.
pub(crate) fn placed_in_host_written(address: u64, desc: &[u32; 14]) {
    let hit = {
        let map = HOST_WRITTEN_AT.lock().unwrap_or_else(|e| e.into_inner());
        map.range(..=address)
            .next_back()
            .filter(|(at, d)| address < **at + d.0)
            .map(|(at, d)| (*at, *d))
    };
    if let Some((at, (bytes, width, height, layers_levels, format, _))) = hit {
        static SAID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 200 {
            tracing::debug!(
                view_address = format_args!("{address:#x}"),
                view_offset = address - at,
                view_width = desc[4],
                view_height = desc[6],
                view_layers_levels = format_args!("{:#x}", desc[7]),
                view_format = desc[8],
                copied_address = format_args!("{at:#x}"),
                copied_bytes = bytes,
                copied_width = width,
                copied_height = height,
                copied_layers_levels = format_args!("{layers_levels:#x}"),
                copied_format = format,
                "placed textures: a view lies in the memory of a texture the host copied into: its own host copy holds none of what the copy wrote (the first 200)"
            );
        }
    }
}

/// Whether the host GPU wrote `resource` by a copy or resolve
/// ([`host_written`]): its host copy cannot be made again from title
/// memory. `resource` is a live resource.
pub(crate) fn host_wrote(resource: usize) -> bool {
    crate::resource::host_wrote(resource as This)
}

/// The title released a resource.
pub(crate) fn forget(resource: usize) {
    // Its memory may be given to other textures now (one run: most of the
    // lines of `placed_in_host_written` were views in memory a released
    // texture had held).
    HOST_WRITTEN_AT.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, d| d.5 != resource);
    // Drop retired plans outside the cache lock; releasing their GPU
    // buffers may enter the driver. A released source invalidates its
    // plans even while the destination is still alive.
    let retired = {
        let mut through = THROUGH.lock().unwrap_or_else(|e| e.into_inner());
        through.as_mut().map_or_else(Vec::new, |plans| plans.remove_resource(resource))
    };
    drop(retired);
}

/// Diagnostics, since the last line and since the start: uses of a texture
/// the title fills whose host copy no statement fed and no list wrote
/// ([`used`]).
#[cfg(feature = "diagnostics")]
static UNFED: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// Diagnostics: a use of title texture `resource`, one the title fills
/// ([`title_written`]): a table's read, a copy's source, the upscaler's
/// input (not the making of a slot). A host copy the title's events feed is
/// counted by them (`crate::texevents::serves`, with its check); one no
/// statement fed and no list wrote holds zeros, and is counted here and
/// named once per description (the first 64): what it is, how it came to
/// be and whether the title's events reach it
/// (`crate::resource::describe_at`). A kind named here in the world is a
/// kind of texture with no statement.
#[cfg(feature = "diagnostics")]
pub(crate) fn used(resource: This) {
    if crate::texevents::serves(resource) || crate::resource::host_wrote(resource) {
        return;
    }
    for n in &UNFED {
        n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let Some((memory, desc)) = crate::resource::texture_memory(resource) else { return };
    let (width, height, slices, levels, format) = desc.brief();
    let shape = format!("{width}x{height}x{slices}, {levels} levels, format {format}");
    {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= 64 || seen.contains(&shape) {
            return;
        }
        seen.push(shape.clone());
    }
    tracing::debug!(
        frame = crate::frame::current(),
        address = format_args!("{:#x}", memory as usize),
        texture = %crate::resource::describe_at(memory as u64, Some(resource)),
        "a texture used before any statement of the title's or copy on the card reached it, of a description not \
         named yet: {shape}"
    );
}

/// Diagnostics: the line of [`used`], per frame since the last.
#[cfg(feature = "diagnostics")]
pub(crate) fn unfed_line(frames: f64) {
    use std::sync::atomic::Ordering::Relaxed;
    tracing::debug!(
        "  textures used before any statement of the title's or copy on the card reached them (a table's read, a \
         copy's source, the upscaler's input; their host copies hold zeros) per frame: {:.2}, since the start {}",
        UNFED[0].swap(0, Relaxed) as f64 / frames,
        UNFED[1].load(Relaxed),
    );
}

/// Whether a host texture's contents are the title's to state (it fills
/// them itself): a texture the host GPU does not render to or write.
#[cfg(feature = "diagnostics")]
pub(crate) fn title_written(texture: &ID3D12Resource) -> bool {
    const TARGET_DEPTH_UNORDERED: i32 = 0x7;
    // SAFETY: a live resource.
    unsafe { texture.GetDesc() }.Flags.0 & TARGET_DEPTH_UNORDERED == 0
}

/// One subresource to detile into upload memory: the title's level and
/// array slice, and where its rows go (the footprint's offset is from
/// `data`) with their count.
pub(crate) struct Part {
    pub(crate) mip: u32,
    pub(crate) slice: u32,
    pub(crate) footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    pub(crate) rows: u32,
}

/// Full padded byte span used by the CPU detiler, not just the bytes
/// reported by GetCopyableFootprints (which may omit final row padding).
pub(crate) fn padded_footprint_end(f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, rows: u32) -> Option<u64> {
    let pitch = u64::from(f.Footprint.RowPitch);
    let depth = u64::from(f.Footprint.Depth);
    if pitch == 0 || rows == 0 || depth == 0 {
        return None;
    }
    let end = f.Offset.checked_add(pitch.checked_mul(u64::from(rows))?.checked_mul(depth)?)?;
    (end <= isize::MAX as u64).then_some(end)
}

#[test]
fn nexus_padded_footprint_accounts_for_last_row_and_overflow() {
    let mut f = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    f.Offset = 512;
    f.Footprint.RowPitch = 256;
    f.Footprint.Depth = 2;
    assert_eq!(padded_footprint_end(&f, 3), Some(2048));
    assert_eq!(padded_footprint_end(&f, 0), None);
    f.Offset = u64::MAX - 64;
    assert_eq!(padded_footprint_end(&f, 3), None);
    f.Offset = 0;
    f.Footprint.RowPitch = u32::MAX;
    f.Footprint.Depth = u32::MAX;
    assert_eq!(padded_footprint_end(&f, u32::MAX), None);
}

/// Detiles the subresources `parts` of a texture laid out as `layout` from
/// `tiled` (its memory from the start, at least as far as the levels named
/// reach) into upload memory at `data`. False if one could not be detiled
/// (said once).
pub(crate) fn detile_into(layout: &larp_formats::texture::Layout, tiled: &[u8], data: *mut u8, allocated: u64, parts: &[Part]) -> bool {
    let _zone = larp_tracy::zone!("texture: detile");
    if data.is_null() || allocated > isize::MAX as u64 || parts.iter().any(|p| {
        padded_footprint_end(&p.footprint, p.rows).is_none_or(|end| end > allocated)
    }) {
        once!(allocated, "texture: invalid padded upload footprint");
        return false;
    }
    for p in parts {
        let f = p.footprint.Footprint;
        let pitch = f.RowPitch as usize;
        let len = pitch * p.rows as usize * f.Depth as usize;
        // SAFETY: all padded spans were checked against the allocation.
        let linear = unsafe { std::slice::from_raw_parts_mut(data.add(p.footprint.Offset as usize), len) };
        if let Err(e) = layout.detile(tiled, p.mip, p.slice, linear, pitch, pitch * p.rows as usize) {
            once!(?e, mip = p.mip, slice = p.slice, desc = ?layout.desc, "texture of a title event not detiled");
            return false;
        }
    }
    true
}

/// Whether `[at, at + len)` is committed memory (streamed textures may be
/// unmapped until their pages arrive).
fn checked_texture_end(start: usize, len: usize) -> Option<usize> {
    if len != 0 && start == 0 { return None; }
    start.checked_add(len)
}

#[test]
fn nexus_texture_probe_rejects_null_and_wrapped_ranges() {
    assert_eq!(checked_texture_end(0, 0), Some(0));
    assert_eq!(checked_texture_end(0, 1), None);
    assert_eq!(checked_texture_end(4096, 8192), Some(12288));
    assert_eq!(checked_texture_end(usize::MAX - 3, 4), None);
}

pub(crate) fn committed(at: *const u8, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    if checked_texture_end(at as usize, len).is_none() { return false; }
    let (there, of) = readable(at as usize, len, true);
    there == of
}

// The two questions above and below are not put to `VirtualQuery`, which
// answers with the length of the run of pages in the same state, found by
// walking the page tables to the run's end: 8.8 ms for one question in the
// title's 1.1 GB block (round 6). Asked three or more times for each of
// 3,000 textures a frame, the walks took 208-264 ms a frame, and
// the submitting thread's write-watch askings waited behind them (one run:
// 8-22 askings a frame of 6-21 ms each, 46-172 ms).

/// Of the kernel's pages that hold `[at, at + len)` (`len > 0`): how many
/// can be read, and how many there are; with `all`, it stops at the first
/// that cannot. One question to the kernel for up to 256 pages at once
/// (`QueryWorkingSetEx`: the state of each page asked about, no walk); a
/// page not in the working set may still be there (never touched, or
/// trimmed), and a one-byte read through the kernel says.
/// A page that is committed and may not be read counts as not there, which
/// is what the callers ask for: they read or write the memory next.
fn readable(at: usize, len: usize, all: bool) -> (usize, usize) {
    use windows_sys::Win32::System::ProcessStatus::{K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    const KERNEL_PAGE: usize = 4096;
    let (first, last) = (at / KERNEL_PAGE, at.saturating_add(len - 1) / KERNEL_PAGE);
    let of = last - first + 1;
    let mut there = 0;
    // SAFETY: plain data.
    let mut info: [PSAPI_WORKING_SET_EX_INFORMATION; 256] = unsafe { std::mem::zeroed() };
    let mut page = first;
    while page <= last {
        let n = (last - page + 1).min(info.len());
        for (i, entry) in info[..n].iter_mut().enumerate() {
            entry.VirtualAddress = ((page + i) * KERNEL_PAGE) as *mut _;
        }
        // SAFETY: `n` entries of the size given; our own process.
        let asked = unsafe {
            K32QueryWorkingSetEx(
                GetCurrentProcess(),
                info.as_mut_ptr().cast(),
                (n * size_of::<PSAPI_WORKING_SET_EX_INFORMATION>()) as u32,
            )
        } != 0;
        for (i, entry) in info[..n].iter().enumerate() {
            // Bit 0 of the answer: the page is in the working set.
            // SAFETY: plain data the query filled in.
            let valid = asked && unsafe { entry.VirtualAttributes.Flags } & 1 != 0;
            let mut byte = [0u8];
            if valid || crate::host::read_into(((page + i) * KERNEL_PAGE) as *const u8, &mut byte) {
                there += 1;
            } else if all {
                return (there, of);
            }
        }
        page += n;
    }
    (there, of)
}

/// How many bytes of `[at, at + len)` are committed memory: all of a
/// texture that is there, some of one streaming in (its smaller mips lie
/// at the start of its memory, and their pages are mapped first), none of
/// one not there. With neither the first nor the last page committed the
/// answer is none without a look at the pages between (two queries).
/// (Every build: `LARP_FILLED_LEVELS`, `crate::texevents`.)
pub(crate) fn mapped_bytes(at: *const u8, len: usize) -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if len == 0 {
        return 0;
    }
    let start = at as usize;
    let Some(end) = checked_texture_end(start, len) else { return 0; };
    if !committed(at, 1) && !committed((end - 1) as *const u8, 1) {
        return 0;
    }
    // By 64 KiB block, one page asked of each: the title's memory is
    // mapped in blocks of that size (the console's page), and the
    // answer is a measure of how much of a texture has arrived, not a
    // promise that every byte can be read. By page, a texture half there
    // cost a failed kernel read for each of its missing pages at each
    // asking: 1,663 textures "uploaded in part", asked every frame, took
    // 90-160 ms a frame.
    const BLOCK: usize = 64 << 10;
    const KERNEL_PAGE: usize = 4096;
    let last_byte = end - 1;
    let (first, last) = (start / BLOCK, last_byte / BLOCK);
    // SAFETY: plain data.
    let mut info: [PSAPI_WORKING_SET_EX_INFORMATION; 256] = unsafe { std::mem::zeroed() };
    let mut there = 0u64;
    let mut block = first;
    while block <= last {
        let n = (last - block + 1).min(info.len());
        for (i, entry) in info[..n].iter_mut().enumerate() {
            let lo = ((block + i) * BLOCK).max(start);
            entry.VirtualAddress = (lo & !(KERNEL_PAGE - 1)) as *mut _;
        }
        // SAFETY: `n` entries of the size given; our own process.
        let asked = unsafe {
            K32QueryWorkingSetEx(
                GetCurrentProcess(),
                info.as_mut_ptr().cast(),
                (n * size_of::<PSAPI_WORKING_SET_EX_INFORMATION>()) as u32,
            )
        } != 0;
        for (i, entry) in info[..n].iter().enumerate() {
            let base = (block + i) * BLOCK;
            let lo = base.max(start);
            let hi = base.saturating_add(BLOCK).min(end);
            let probe = (lo & !(KERNEL_PAGE - 1)) as *const u8;
            // SAFETY: plain data the query filled in.
            let valid = asked && unsafe { entry.VirtualAttributes.Flags } & 1 != 0;
            let mut byte = [0u8];
            if valid || crate::host::read_into(probe, &mut byte) {
                there += (hi - lo) as u64;
            }
        }
        block += n;
    }
    there
}

#[cfg(test)]
mod nexus_alias_tests {
    use super::*;

    #[test]
    fn nexus_alias_planes_require_matching_subresource_grids() {
        assert_eq!(alias_parts([9, 6, 2], [9, 6, 2]), Some(108));
        assert_eq!(alias_parts([4, 3, 1], [3, 4, 1]), None);
        assert_eq!(alias_parts([4, 3, 2], [4, 3, 1]), None);
        assert_eq!(alias_parts([0, 1, 1], [0, 1, 1]), None);
        assert_eq!(alias_parts([u32::MAX, 2, 2], [u32::MAX, 2, 2]), None);
    }

    #[test]
    fn alias_plans_distinguish_sources_and_invalidate_both_ends() {
        let a = AliasKey { placed: 1, source: 2 };
        let b = AliasKey { placed: 1, source: 3 };
        let mut plans = AliasPlans::new();
        plans.insert(a, 2);
        plans.insert(b, 3);
        assert_eq!(plans.get(&a), Some(&2));
        assert_eq!(plans.get(&b), Some(&3));
        assert!(plans.remove_resource(999).is_empty());
        assert_eq!(plans.remove_resource(2), [2]);
        assert!(plans.get(&a).is_none());
        assert!(plans.get(&b).is_some());
        assert_eq!(plans.remove_resource(1), [3]);
        assert!(plans.plans.is_empty());
        assert!(plans.endpoints.is_empty());
        plans.insert(a, 4);
        plans.insert(b, 5);
        assert_eq!(plans.remove_resource(1), [4, 5]);
        assert!(plans.plans.is_empty());
        assert!(plans.endpoints.is_empty());
    }
}
