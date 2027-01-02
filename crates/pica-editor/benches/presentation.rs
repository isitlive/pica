//! Presenting one huge top-level block: a 50 000-item list
//! (`cargo bench -p pica-editor --bench presentation`).

#![allow(clippy::unwrap_used, missing_docs)]

use criterion::{Criterion, criterion_group, criterion_main};
use pica_buffer::{BufferOffset, Rope};
use pica_editor::{ProjectionPolicy, ViewportProjection, present_block, present_block_range};
use pica_markdown::{DialectFlags, SyntaxTree};

const ITEMS: usize = 50_000;

fn presentation(c: &mut Criterion) {
    let text: String = (0..ITEMS)
        .map(|i| format!("- 项目 {i} 🙂 **粗体** [链接](a.md) and `code`\n"))
        .collect();
    let mid = text.len() / 2;
    let viewport_start = text.floor_char_boundary(mid);
    let viewport_end = text.ceil_char_boundary((mid + 4096).min(text.len()));
    let viewport = BufferOffset::new(viewport_start)..BufferOffset::new(viewport_end);
    let rope = Rope::from(text);
    let tree = SyntaxTree::parse(&rope.reader(), DialectFlags::pica());
    let map = ViewportProjection::new(&rope, &tree, ProjectionPolicy::LiveWysiwyg, &[], None);
    let mut group = c.benchmark_group("present_50k_item_list");
    group.sample_size(10);
    group.bench_function("whole_block", |b| {
        b.iter(|| std::hint::black_box(present_block(&rope, &tree, &map, 0)));
    });
    group.bench_function("viewport_slice_4k", |b| {
        b.iter(|| {
            std::hint::black_box(present_block_range(&rope, &tree, &map, 0, viewport.clone()))
        });
    });
    group.finish();
}

criterion_group!(benches, presentation);
criterion_main!(benches);
