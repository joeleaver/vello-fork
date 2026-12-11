// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Reading each frame's bump counters back, and what the renderer does with
//! them (rinch-patch: vello-fork #1, #3, #4, #13, and the learned sizes of
//! rinch #3300): a frame that overflowed is reported through
//! [`Renderer::check_frames`] for drawing again, and the sizes later frames
//! get follow what frames needed ([`vello_encoding::BumpPolicy`]).

use std::sync::{Arc, OnceLock};

use vello_encoding::{BumpAllocators, ConfigUniform, Observed};
use wgpu::Device;

use crate::{BumpReport, Renderer, recording};

/// What has become of the frames [`Renderer::render_to_texture`] submitted,
/// from [`Renderer::check_frames`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FrameCheck {
    /// Every frame has been accounted for, and none needs drawing again.
    Settled,
    /// Some frames' counters are still on their way back: check again later.
    Pending,
    /// A frame overflowed and was left undrawn, and its buffers have been
    /// grown, or its counters could not be had and it may have. Whatever it
    /// drew is wrong until it is drawn again. A check after this one says how
    /// the frames still in flight fared.
    Lost,
}

/// How many frames' counters can be on their way back at once. A split frame
/// counts each of its slices. A frame finding this many pushes out the oldest,
/// whose counters are then never seen, so that frame counts as lost: a later
/// frame does not redraw what it drew when that was a kept slice.
pub(crate) const MAX_BUMP_READBACKS: usize = 64;

/// A frame's allocation counters on their way back from the GPU. Once read,
/// the download goes back to the engine's pool for a later frame; dropped
/// unread (pushed out, or its mapping failed), it is freed.
pub(crate) struct BumpReadback {
    download: wgpu::Buffer,
    /// Set by the map callback: whether the download mapped.
    mapped: Arc<OnceLock<bool>>,
    /// The config the frame was recorded with.
    config: ConfigUniform,
    /// Its scene's deepest nesting of clips and layers, for a [`BumpReport`].
    max_open_clips: u32,
}

/// The largest buffer a bump allocation can use on `device`.
pub(crate) fn max_bump_bytes(device: &Device) -> u64 {
    let limits = device.limits();
    limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
}

/// The allocation counters in a mapped download, which this unmaps.
fn read_bump_download(download: &wgpu::Buffer) -> Option<BumpAllocators> {
    let bump = {
        let mapped = download.slice(..).get_mapped_range().ok()?;
        bytemuck::pod_read_unaligned(&mapped[..size_of::<BumpAllocators>()])
    };
    download.unmap();
    Some(bump)
}

impl Renderer {
    /// What has become of the frames [`Self::render_to_texture`] submitted.
    /// This never waits for the GPU. See [`FrameCheck`].
    ///
    /// [`Lost`](FrameCheck::Lost) means drawing the frame again can help: a
    /// frame that needs more than the device's largest buffer is logged and
    /// not reported, since it would fail again every time.
    ///
    /// This does not report a lost device: it polls the device, and on a lost
    /// device `Device::poll` panics rather than returning an error (wgpu holds
    /// it fatal; seen on Vulkan). A host that means to survive a device loss
    /// cannot do so past a call to this or to [`Self::render_to_texture`]
    /// while readbacks are out.
    pub fn check_frames(&mut self, device: &Device) -> FrameCheck {
        self.collect_bump_readbacks(device, max_bump_bytes(device));
        if std::mem::take(&mut self.frame_lost) {
            FrameCheck::Lost
        } else if self.bump_readbacks.is_empty() {
            FrameCheck::Settled
        } else {
            FrameCheck::Pending
        }
    }

    /// Keep a [`BumpReport`] of each frame whose counters
    /// [`Self::check_frames`] takes in from now on, at most `capacity` of
    /// them (the newest), until [`Self::take_bump_reports`] drains them. 0
    /// stops and drops those kept. Off by default; off, nothing is kept.
    ///
    /// Only frames of the robust path report: on the GPU, not `use_cpu`, not
    /// on WebAssembly. For measuring the rules that size the buffers
    /// ([`vello_encoding::BumpSizes::initial`]).
    pub fn record_bump_reports(&mut self, capacity: usize) {
        self.bump_reports.set_capacity(capacity);
    }

    /// The [`BumpReport`]s kept since the last take, oldest first. Recording
    /// goes on; this only drains.
    pub fn take_bump_reports(&mut self) -> Vec<BumpReport> {
        self.bump_reports.take()
    }

    /// Limits the frames whose counters can be on their way back, so that a
    /// test can have one pushed out without outrunning the GPU 64 times.
    #[doc(hidden)]
    pub fn set_bump_readback_limit(&mut self, limit: usize) {
        self.bump_readback_limit = limit.max(1);
    }

    /// Starts reading back the counters of a frame that has been submitted.
    /// The answer arrives when the device is next polled.
    pub(crate) fn queue_bump_readback(
        &mut self,
        buf: recording::BufferProxy,
        config: ConfigUniform,
        max_open_clips: u32,
    ) {
        let Some(download) = self.engine.take_download(buf) else {
            return;
        };
        while self.bump_readbacks.len() >= self.bump_readback_limit {
            self.bump_readbacks.pop_front();
            log::debug!("vello: a frame's counters were pushed out unread");
            self.frame_lost = true;
        }
        let mapped = Arc::new(OnceLock::new());
        let answer = mapped.clone();
        download
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = answer.set(result.is_ok());
            });
        self.bump_readbacks.push_back(BumpReadback {
            download,
            mapped,
            config,
            max_open_clips,
        });
    }

    /// Takes in the counters that have come back, without waiting for the ones
    /// that have not, growing the buffers for any frame that overflowed.
    pub(crate) fn collect_bump_readbacks(&mut self, device: &Device, max_bytes: u64) {
        if self.bump_readbacks.is_empty() {
            return;
        }
        // An error here is a poll that can be made again. On a lost device
        // there is no error: `Device::poll` panics, wgpu holding that fatal.
        let _ = device.poll(wgpu::PollType::Poll);
        while let Some(&mapped) = self.bump_readbacks.front().and_then(|r| r.mapped.get()) {
            let BumpReadback {
                download,
                config,
                max_open_clips,
                ..
            } = self.bump_readbacks.pop_front().expect("just looked at");
            let bump = mapped.then(|| read_bump_download(&download)).flatten();
            let Some(bump) = bump else {
                // Nothing says this frame fitted.
                log::warn!("vello: a frame's counters could not be read");
                self.frame_lost = true;
                continue;
            };
            // Read and unmapped: the next frame's counters come back in it.
            self.engine.recycle_download(download);
            let config = &config;
            self.bump_reports
                .record(&bump, config, max_open_clips, max_bytes);
            let (width, height) = (config.target_width, config.target_height);
            let had = vello_encoding::BumpSizes::of(config);
            // What the initial sizes are derived from, beside what the frame
            // used: the counts a recalibration of `BumpSizes::initial` reads.
            let layout = &config.layout;
            log::debug!(
                "vello: a {width}x{height} frame of {} path tags, {} paths, {} draw objects and {} clips used {bump:?} of {had:?}",
                layout.path_tags_size(),
                layout.n_paths,
                layout.n_draw_objects,
                layout.n_clips
            );
            match self
                .bump_policy
                .observe(config, &bump, max_open_clips, max_bytes)
            {
                Observed::Fitted => {}
                Observed::TooLarge => log::warn!(
                    "vello: a {width}x{height} frame needs more than the device's largest buffer ({max_bytes} bytes); it was not drawn ({bump:?})"
                ),
                Observed::Grown(grown) => {
                    log::info!(
                        "vello: a {width}x{height} frame ran out of buffer space and went out undrawn ({bump:?}); the buffers are now {grown:?}"
                    );
                    self.frame_lost = true;
                }
            }
        }
    }
}
