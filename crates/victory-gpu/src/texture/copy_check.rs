//! Release opt-in validation and fault-thread context for recorded texture uploads.

use std::cell::Cell;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Once, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::{Staging, This};
use crate::resource::HostTexture;

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("FOXHOUND_TEXTURE_COPY_CHECK").is_some_and(|value| value == "1")
    })
}

#[derive(Clone, Copy)]
struct Resource {
    raw: usize,
    desc: D3D12_RESOURCE_DESC,
    heap: Result<(D3D12_HEAP_PROPERTIES, D3D12_HEAP_FLAGS), i32>,
}

impl Resource {
    fn capture(resource: &ID3D12Resource) -> Self {
        let mut flags = D3D12_HEAP_FLAG_NONE;
        let mut properties = D3D12_HEAP_PROPERTIES::default();
        // SAFETY: the callers hold the resource; the outputs are ours.
        let (desc, heap) = unsafe {
            (
                resource.GetDesc(),
                resource.GetHeapProperties(Some(&mut properties), Some(&mut flags)),
            )
        };
        Self {
            raw: resource.as_raw() as usize,
            desc,
            heap: heap.map(|()| (properties, flags)).map_err(|e| e.code().0),
        }
    }
}

#[derive(Clone, Copy)]
struct Record {
    source: Resource,
    destination: Resource,
    list: (usize, D3D12_COMMAND_LIST_TYPE),
    title_resource: usize,
    source_range: (u64, u64),
    generations: (u64, u64),
    references: (usize, usize),
    // Staging and destination allocation/ownership at recording time.
    staging_piece: bool,
    pooled_destination: bool,
    tiled: [bool; 2],
    aliased: bool,
    ahead: u8,
    submitted_state: u32,
    frame: u64,
    streaming_us: Option<u64>,
    first_subresource: Option<u32>,
    subresource: Option<u32>,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    rows: u32,
    row_bytes: u64,
    end: u64,
}

impl std::fmt::Display for Record {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "list={:#x}/{:?} title={:#x} frame={} streaming_us={:?} dst={:#x} {:?} heap={:?} src={:#x} {:?} heap={:?} \
             generations(dst,staging)={:?} arc_counts(dst,staging)={:?} source_range(base,len)={:?} staging_piece={} \
             pooled_destination={} tiled(dst,staging)={:?} alias_barrier={} upload_ahead_state={} tracked_submitted_state={:#x} \
             first_subresource={:?} subresource={:?} footprint={:?} rows={} row_bytes={} source_end={}",
            self.list.0,
            self.list.1,
            self.title_resource,
            self.frame,
            self.streaming_us,
            self.destination.raw,
            self.destination.desc,
            self.destination.heap,
            self.source.raw,
            self.source.desc,
            self.source.heap,
            self.generations,
            self.references,
            self.source_range,
            self.staging_piece,
            self.pooled_destination,
            self.tiled,
            self.aliased,
            self.ahead,
            self.submitted_state,
            self.first_subresource,
            self.subresource,
            self.footprint,
            self.rows,
            self.row_bytes,
            self.end,
        )
    }
}

thread_local! {
    static ACTIVE: Cell<Option<Record>> = const { Cell::new(None) };
}

/// The checked copy in progress on this thread. The handler only reads
/// values captured before entering D3D12, without a COM call or a lock.
pub fn active_texture_copy() -> Option<String> {
    ACTIVE
        .try_with(Cell::get)
        .ok()
        .flatten()
        .map(|record| format!("  active texture copy: {record}"))
}

pub(super) struct Active(Option<Record>);

impl Active {
    fn set(record: Record) -> Self {
        Self(ACTIVE.replace(Some(record)))
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

pub(super) struct Upload(Record);

impl Upload {
    pub(super) fn new(
        list: &ID3D12GraphicsCommandList,
        resource: This,
        copy: &Arc<HostTexture>,
        staging: &Arc<Staging>,
        source: &ID3D12Resource,
        source_range: (u64, u64),
        aliases: bool,
    ) -> Self {
        static FIRST: Once = Once::new();
        FIRST.call_once(|| {
            tracing::info!("texture copy validation enabled (FOXHOUND_TEXTURE_COPY_CHECK=1)")
        });
        Self(Record {
            source: Resource::capture(source),
            destination: Resource::capture(&copy.texture),
            // SAFETY: the caller holds the command list.
            list: (list.as_raw() as usize, unsafe { list.GetType() }),
            title_resource: resource as usize,
            source_range,
            generations: (copy.serial, staging.serial),
            references: (Arc::strong_count(copy), Arc::strong_count(staging)),
            staging_piece: source.as_raw() == staging.buffer.as_raw() && staging._piece.is_some(),
            pooled_destination: crate::pool::pooled(&copy.texture),
            tiled: [copy.tiled.is_some(), staging.on_demand],
            aliased: aliases,
            ahead: copy.ahead.load(Relaxed),
            submitted_state: copy.state.load(Relaxed),
            frame: crate::frame::current(),
            streaming_us: None,
            first_subresource: staging.first.checked_sub(staging.level0),
            subresource: None,
            footprint: Default::default(),
            rows: 0,
            row_bytes: 0,
            end: 0,
        })
    }

    pub(super) fn enter(
        &self,
        part: usize,
        footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        rows: u32,
    ) -> Active {
        let mut record = self.0;
        record.streaming_us =
            crate::streaming_timing::start().map(crate::streaming_timing::since_origin);
        record.subresource = record
            .first_subresource
            .and_then(|first| first.checked_add(u32::try_from(part).ok()?));
        record.footprint = footprint;
        record.rows = rows;
        if let Err(problem) = record.check() {
            crate::host::fail(format_args!(
                "invalid texture upload before CopyTextureRegion ({problem}): {record}"
            ));
        }
        Active::set(record)
    }
}

impl Record {
    fn check(&mut self) -> Result<(), &'static str> {
        let src = &self.source.desc;
        let dst = &self.destination.desc;
        if src.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER
            || self.source.raw == self.destination.raw
        {
            return Err("the source must be a separate buffer");
        }
        if self.generations.0 != self.generations.1 {
            return Err("staging belongs to another destination");
        }
        let subresource = self.subresource.ok_or("invalid subresource index")?;
        let arrays = match dst.Dimension {
            D3D12_RESOURCE_DIMENSION_TEXTURE1D | D3D12_RESOURCE_DIMENSION_TEXTURE2D => {
                u32::from(dst.DepthOrArraySize)
            }
            D3D12_RESOURCE_DIMENSION_TEXTURE3D => 1,
            _ => return Err("the destination must be a texture"),
        };
        if dst.SampleDesc.Count != 1 || subresource >= arrays * u32::from(dst.MipLevels) {
            return Err("unsupported sample count or subresource outside plane 0");
        }
        let host = crate::host::host().ok_or("no host device for footprint query")?;
        let mut expected = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut rows = 0;
        let mut total = 0;
        // SAFETY: the description of the live destination; one entry per output.
        unsafe {
            host.device.GetCopyableFootprints(
                dst,
                subresource,
                1,
                0,
                Some(&mut expected),
                Some(&mut rows),
                Some(&mut self.row_bytes),
                Some(&mut total),
            );
        }
        if total == u64::MAX {
            return Err("D3D12 rejected the destination footprint");
        }
        let want = expected.Footprint;
        let have = self.footprint.Footprint;
        if (have.Format, have.Width, have.Height, have.Depth, self.rows)
            != (want.Format, want.Width, want.Height, want.Depth, rows)
        {
            return Err(
                "staging format, dimensions or row count differ from the destination footprint",
            );
        }
        let relative = self.footprint.Offset;
        let (base, len) = self.source_range;
        let offset = base.checked_add(relative).ok_or("source offset overflow")?;
        self.footprint.Offset = offset;
        self.end = check_range(
            offset,
            have.RowPitch,
            rows,
            have.Depth,
            self.row_bytes,
            (base, len),
            src.Width,
        )?;
        Ok(())
    }
}

fn check_range(
    offset: u64,
    pitch: u32,
    rows: u32,
    depth: u32,
    row_bytes: u64,
    (base, len): (u64, u64),
    capacity: u64,
) -> Result<u64, &'static str> {
    if !offset.is_multiple_of(u64::from(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT))
        || !pitch.is_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT)
        || row_bytes == 0
        || row_bytes > u64::from(pitch)
    {
        return Err("invalid source offset, row pitch or row size");
    }
    // Footprints may omit the padding of the last row of the last slice.
    let preceding = (u64::from(rows) * u64::from(depth))
        .checked_sub(1)
        .ok_or("empty footprint")?;
    let end = preceding
        .checked_mul(u64::from(pitch))
        .and_then(|bytes| bytes.checked_add(row_bytes))
        .and_then(|bytes| offset.checked_add(bytes))
        .ok_or("source range overflow")?;
    let limit = base.checked_add(len).ok_or("source allocation overflow")?;
    if offset < base || end > limit || limit > capacity {
        return Err("copy exceeds the staging allocation or source buffer");
    }
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::check_range;

    #[test]
    fn captured_bc1_and_bc7_intervals_fit() {
        let buffer = 64 << 20;
        assert_eq!(
            check_range(23_515_648, 256, 64, 1, 256, (23_515_648, 16_384), buffer),
            Ok(23_532_032)
        );
        assert_eq!(
            check_range(19_187_200, 1024, 32, 1, 1024, (19_187_200, 32_768), buffer),
            Ok(19_219_968)
        );
    }

    #[test]
    fn last_row_may_be_unpadded_and_pool_piece_is_a_separate_bound() {
        assert_eq!(check_range(512, 256, 2, 2, 8, (512, 776), 2048), Ok(1288));
        assert!(check_range(512, 256, 2, 2, 8, (512, 775), 2048).is_err());
        assert!(check_range(512, 256, 2, 2, 8, (512, 776), 1287).is_err());
    }

    #[test]
    fn rejects_invalid_alignment_pitch_and_overflow() {
        assert!(check_range(256, 256, 1, 1, 8, (0, 1024), 1024).is_err());
        assert!(check_range(0, 128, 1, 1, 8, (0, 1024), 1024).is_err());
        assert!(check_range(0, 256, 1, 1, 257, (0, 1024), 1024).is_err());
        assert!(check_range(0, 256, 0, 1, 8, (0, 1024), 1024).is_err());
        assert!(check_range(0, 256, u32::MAX, u32::MAX, 8, (0, 1024), 1024).is_err());
    }
}
