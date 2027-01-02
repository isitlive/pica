use super::*;

#[test]
fn node_length_is_the_sum_of_its_children() {
    let marker = GreenNode::new(
        SyntaxKind::HeadingMarker,
        NodeFlags::empty(),
        vec![GreenToken::new(TokenKind::HashRun, 2).into()],
    );
    let heading = GreenNode::new(
        SyntaxKind::Heading,
        NodeFlags::empty(),
        vec![
            marker.into(),
            GreenToken::new(TokenKind::Whitespace, 1).into(),
            GreenToken::new(TokenKind::Text, 6).into(),
            GreenToken::new(TokenKind::LineEnding, 2).into(),
        ],
    );
    assert_eq!(heading.text_len(), 11);
    assert_eq!(heading.children().len(), 4);
    assert_eq!(heading.kind(), SyntaxKind::Heading);
}

#[test]
fn independently_built_trees_compare_structurally() {
    let build = |flags| {
        GreenNode::new(
            SyntaxKind::FencedCodeBlock,
            flags,
            vec![GreenToken::new(TokenKind::BacktickRun, 3).into()],
        )
    };
    assert_eq!(
        build(NodeFlags::MISSING_CLOSE),
        build(NodeFlags::MISSING_CLOSE)
    );
    assert_ne!(build(NodeFlags::MISSING_CLOSE), build(NodeFlags::empty()));
}

#[test]
fn document_traversal_does_not_retain_a_compatibility_flat() {
    fn document() -> Arc<GreenNode> {
        GreenNode::new_document(
            (0..128)
                .map(|_| BlockMeta {
                    child: GreenNode::new(
                        SyntaxKind::Paragraph,
                        NodeFlags::empty(),
                        vec![GreenToken::new(TokenKind::Text, 1).into()],
                    )
                    .into(),
                })
                .collect(),
        )
    }

    let root = document();
    let before = root.retained_bytes(&mut Default::default());
    assert_eq!(root.children_iter().count(), 128);
    assert_eq!(
        crate::red::RedNode::new_root(Arc::clone(&root))
            .children()
            .count(),
        128
    );
    let other = document();
    assert_eq!(root, other);
    let hash = |node: &Arc<GreenNode>| {
        let mut state = std::collections::hash_map::DefaultHasher::new();
        node.hash(&mut state);
        state.finish()
    };
    assert_eq!(hash(&root), hash(&other));
    assert_eq!(root.retained_bytes(&mut Default::default()), before);
    assert!(root.document().unwrap().flat.get().is_none());

    // The old slice API remains available to non-hot compatibility users.
    assert_eq!(root.children().len(), 128);
    assert!(root.document().unwrap().flat.get().is_some());
    assert!(root.retained_bytes(&mut Default::default()) > before);
}

#[test]
fn packed_children_match_the_unpacked_tree_without_allocating_a_flat_slice() {
    use crate::{DialectFlags, RedElement, RedNode, ReferenceIndex, parse_inline, tokenize};
    use pica_buffer::BufferOffset;

    let input = "段落 text *with emphasis* 🙂\r\n";
    let children: Vec<_> = tokenize(input).map(GreenChild::Token).collect();
    let packed = GreenNode::new(
        SyntaxKind::InlineContent,
        NodeFlags::empty(),
        children.clone(),
    );
    let unpacked = Arc::new(GreenNode {
        kind: packed.kind,
        text_len: packed.text_len,
        flags: packed.flags,
        children: Children::Many(children.into()),
    });
    assert!(packed.has_packed_tokens());
    assert_eq!(packed, unpacked);
    let hash = |node: &GreenNode| {
        let mut state = std::collections::hash_map::DefaultHasher::new();
        node.hash(&mut state);
        state.finish()
    };
    assert_eq!(hash(&packed), hash(&unpacked));
    assert_eq!(packed.first_line_ending(), unpacked.first_line_ending());

    let packed_red = RedNode::new_root(Arc::clone(&packed));
    let unpacked_red = RedNode::new_root(Arc::clone(&unpacked));
    let spans = |root: &RedNode| {
        root.children()
            .filter_map(|child| match child {
                RedElement::Token(token) => Some((token.kind(), token.range())),
                RedElement::Node(_) => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(spans(&packed_red), spans(&unpacked_red));
    assert!(packed_red.child_nodes().next().is_none());
    let resolved = |node: &GreenNode| {
        parse_inline(
            input,
            node,
            BufferOffset::ZERO,
            &ReferenceIndex::default(),
            DialectFlags::pica(),
        )
    };
    let bytes = packed.retained_bytes(&mut Default::default());
    assert_eq!(resolved(&packed), resolved(&unpacked));
    assert_eq!(packed.retained_bytes(&mut Default::default()), bytes);
    assert_eq!(packed.children(), unpacked.children());
    assert!(packed.retained_bytes(&mut Default::default()) > bytes);
}

#[test]
fn token_kinds_and_full_width_lengths_round_trip() {
    let lengths = [0, 1, 2, 3, 4, 127, 128, 16_384, 70_000, u32::MAX];
    let children: Vec<_> = TOKEN_KINDS
        .iter()
        .copied()
        .flat_map(|kind| lengths.map(move |len| GreenToken::new(kind, len).into()))
        .collect();
    let run = TokenRun::pack(&children).unwrap();
    assert!(
        run.iter()
            .map(GreenChild::Token)
            .eq(children.iter().cloned())
    );
    assert!(run.retained_bytes() < size_of_val(children.as_slice()));
    assert_eq!(run.flat(), children);
}
