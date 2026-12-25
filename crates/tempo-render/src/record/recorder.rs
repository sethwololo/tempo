//! The recorder of one context: the engine records on many threads at once, one context each,
//! and nothing here is shared between them while they do.

use windows::Win32::Graphics::Direct3D12::D3D12_CPU_DESCRIPTOR_HANDLE;

use crate::core::{SkipReason, Skips};
use crate::d3d12::{Buffer, Card, CardError, Closed, Layout, List, QueueKind, Recording, Texture};

/// Records the commands of one context. A list is opened by its first command.
pub struct Recorder<'c> {
    card: &'c Card,
    kind: QueueKind,
    open: Option<List<Recording>>,
    skips: Skips,
}

impl<'c> Recorder<'c> {
    pub fn new(card: &'c Card, kind: QueueKind) -> Recorder<'c> {
        Recorder {
            card,
            kind,
            open: None,
            skips: Skips::default(),
        }
    }

    /// The open list; `None`, counted, where the card gives none.
    fn list(&mut self) -> Option<&mut List<Recording>> {
        if self.open.is_none() {
            match List::new(self.card, self.kind) {
                Ok(list) => self.open = Some(list),
                Err(_) => {
                    self.skips.count(SkipReason::CardLost);
                    return None;
                }
            }
        }
        self.open.as_mut()
    }

    /// Fills a texture with one colour through its target view.
    pub fn clear(&mut self, texture: &Texture, view: D3D12_CPU_DESCRIPTOR_HANDLE, to: [f32; 4]) {
        let Some(list) = self.list() else { return };
        list.change(texture, Layout::Common, Layout::Target);
        list.clear(view, to);
        list.change(texture, Layout::Target, Layout::Common);
    }

    /// Copies a texture's rows to where the processor reads them.
    pub fn read_back(&mut self, texture: &Texture, to: &Buffer) {
        if let Some(list) = self.list() {
            list.copy_rows(texture, to);
        }
    }

    /// Ends the list, if one is open, and hands in what was left out since the last end.
    pub fn end(&mut self, skips: &mut Skips) -> Result<Option<List<Closed>>, CardError> {
        skips.take_in(&mut self.skips);
        self.open.take().map(List::close).transpose()
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;

    use super::*;
    use crate::d3d12::testing::software;
    use crate::d3d12::{Queue, TargetViews, TextureDesc};

    #[test]
    fn a_cleared_target_reads_back_as_its_colour() {
        let Some(test) = software(|_| true) else {
            return;
        };
        let card = &test.card;
        let colour = [1.0, 0.0, 0.2, 1.0];
        let desc = TextureDesc {
            width: 61,
            height: 7,
            format: DXGI_FORMAT_R8G8B8A8_UNORM,
            flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            clear: Some(colour),
        };
        let texture = Texture::new(card, desc).expect("a target");
        let mut views = TargetViews::new(card, 1).expect("a heap for target views");
        let view = views.write(card, 0, &texture);
        let rows = u64::from(texture.row_pitch()) * u64::from(desc.height);
        let back = Buffer::new(
            card,
            D3D12_HEAP_TYPE_READBACK,
            rows,
            D3D12_RESOURCE_FLAG_NONE,
        )
        .expect("a buffer to read");

        let mut skips = Skips::default();
        let mut recorder = Recorder::new(card, QueueKind::Graphics);
        recorder.clear(&texture, view, colour);
        recorder.read_back(&texture, &back);
        let list = recorder.end(&mut skips).expect("the list ends");
        let lists: Vec<_> = list.into_iter().collect();
        assert_eq!((lists.len(), skips.total()), (1, 0));

        let mut queue = Queue::new(card, QueueKind::Graphics).expect("a queue");
        let ticket = queue.submit(&lists).expect("the list runs");
        queue.wait(ticket).expect("the card gets there");
        let bytes = back.read().expect("the rows");
        for y in 0..desc.height as usize {
            let row = &bytes[y * texture.row_pitch() as usize..][..desc.width as usize * 4];
            for texel in row.chunks_exact(4) {
                assert_eq!(texel, [255, 0, 51, 255], "row {y}");
            }
        }
        test.silent();
    }

    #[test]
    fn a_recorder_without_commands_has_no_list() {
        let Some(test) = software(|_| true) else {
            return;
        };
        let mut recorder = Recorder::new(&test.card, QueueKind::Graphics);
        let list = recorder.end(&mut Skips::default()).expect("nothing to end");
        assert!(list.is_none());
        test.silent();
    }
}
