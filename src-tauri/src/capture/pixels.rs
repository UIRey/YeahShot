//! Convert GDI BGRA rows. x86-64 always provides SSE2.
pub(super) fn convert<const OPAQUE: bool>(bytes: &mut [u8]) {
    debug_assert_eq!(bytes.len() % 4, 0);
    #[cfg(target_arch = "x86_64")]
    let bytes = {
        use safe_arch::*;
        let rb = set_splat_i32_m128i(0x00ff00ff);
        let alpha = set_splat_i32_m128i(if OPAQUE { -16777216 } else { 0 });
        let mut blocks = bytes.chunks_exact_mut(16);
        for block in &mut blocks {
            let block: &mut [u8; 16] = block.try_into().unwrap();
            let original = load_unaligned_m128i(block);
            let pair = original & rb;
            let swapped = shl_imm_u32_m128i::<16>(pair) | shr_imm_u32_m128i::<16>(pair);
            store_unaligned_m128i(block, (original & !rb) | swapped | alpha);
        }
        blocks.into_remainder()
    };
    for px in bytes.chunks_exact_mut(4) {
        px.swap(0, 2);
        if OPAQUE {
            px[3] = 255;
        }
    }
}

#[test]
fn conversion_matches_reference_including_unaligned_tails() {
    for n in [0, 1, 2, 3, 4, 5, 7, 11, 1920, 3841] {
        let bytes = (0..4 * n + 2)
            .map(|i| ((i * 73) ^ (i / 9)) as u8)
            .collect::<Vec<_>>();
        for opaque in [false, true] {
            let mut expected = bytes.clone();
            for px in expected[1..1 + 4 * n].chunks_exact_mut(4) {
                px.swap(0, 2);
                if opaque {
                    px[3] = 255;
                }
            }
            let mut actual = bytes.clone();
            let slice = &mut actual[1..1 + 4 * n];
            if opaque {
                convert::<true>(slice)
            } else {
                convert::<false>(slice)
            }
            assert_eq!(actual, expected);
        }
    }
}
