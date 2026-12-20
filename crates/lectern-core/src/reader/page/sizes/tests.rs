// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn size(head: &[u8]) -> Option<(u32, u32)> {
    image_size(head).expect("sizes never fail")
}

// --- Headers made by hand -----------------------------------------------------------

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut head = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    head.extend(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    head.extend([8, 6, 0, 0, 0]);
    head
}

fn gif(width: u16, height: u16) -> Vec<u8> {
    let mut head = b"GIF89a".to_vec();
    head.extend(width.to_le_bytes());
    head.extend(height.to_le_bytes());
    head.extend([0xf7, 0, 0]);
    head
}

/// A JPEG with the segments before its frame: an APP0, then, when `turn` says
/// one, an APP1 of EXIF with that orientation (in the order of bytes `little`).
fn jpeg(width: u16, height: u16, turn: Option<u16>, little: bool) -> Vec<u8> {
    let mut head = vec![0xff, 0xd8, 0xff, 0xe0, 0, 16];
    head.extend(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    if let Some(turn) = turn {
        let two = |n: u16| {
            if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let four = |n: u32| {
            if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let mut tiff = if little {
            b"II*\0".to_vec()
        } else {
            b"MM\0*".to_vec()
        };
        tiff.extend(four(8));
        // Two entries: one that is not the orientation, then the orientation.
        tiff.extend(two(2));
        tiff.extend(two(0x010f));
        tiff.extend(two(2));
        tiff.extend(four(1));
        tiff.extend(four(0));
        tiff.extend(two(0x0112));
        tiff.extend(two(3));
        tiff.extend(four(1));
        tiff.extend(two(turn));
        tiff.extend([0, 0]);
        let mut segment = b"Exif\0\0".to_vec();
        segment.extend(tiff);
        head.extend([0xff, 0xe1]);
        head.extend(
            u16::try_from(segment.len() + 2)
                .expect("short")
                .to_be_bytes(),
        );
        head.extend(segment);
    }
    // A table, a fill, and the frame.
    head.extend([0xff, 0xdb, 0, 4, 0, 0, 0xff, 0xff, 0xc0, 0, 17, 8]);
    head.extend(height.to_be_bytes());
    head.extend(width.to_be_bytes());
    head.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    head
}

fn webp_lossy(width: u16, height: u16) -> Vec<u8> {
    let mut head = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a".to_vec();
    head.extend(width.to_le_bytes());
    head.extend(height.to_le_bytes());
    head
}

fn webp_lossless(width: u32, height: u32) -> Vec<u8> {
    let mut head = b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f".to_vec();
    head.extend(((width - 1) | ((height - 1) << 14)).to_le_bytes());
    head
}

fn webp_extended(width: u32, height: u32) -> Vec<u8> {
    let mut head = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x10\0\0\0".to_vec();
    head.extend(&(width - 1).to_le_bytes()[..3]);
    head.extend(&(height - 1).to_le_bytes()[..3]);
    head
}

fn bmp(width: i32, height: i32) -> Vec<u8> {
    let mut head = b"BM\0\0\0\0\0\0\0\0\x36\0\0\0".to_vec();
    head.extend(40_u32.to_le_bytes());
    head.extend(width.to_le_bytes());
    head.extend(height.to_le_bytes());
    head.extend([1, 0, 24, 0]);
    head
}

fn bmp_old(width: u16, height: u16) -> Vec<u8> {
    let mut head = b"BM\0\0\0\0\0\0\0\0\x1a\0\0\0".to_vec();
    head.extend(12_u32.to_le_bytes());
    head.extend(width.to_le_bytes());
    head.extend(height.to_le_bytes());
    head.extend([1, 0, 24, 0]);
    head
}

fn ico(sides: &[(u8, u8)]) -> Vec<u8> {
    let mut head = vec![0, 0, 1, 0];
    head.extend(u16::try_from(sides.len()).expect("few").to_le_bytes());
    for &(width, height) in sides {
        head.extend([width, height, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 22, 0, 0, 0]);
    }
    head
}

/// A box of the ISO base media format.
fn chunk(name: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut chunk = u32::try_from(payload.len() + 8)
        .expect("short")
        .to_be_bytes()
        .to_vec();
    chunk.extend(name);
    chunk.extend(payload);
    chunk
}

fn ispe(width: u32, height: u32) -> Vec<u8> {
    let mut payload = vec![0; 4];
    payload.extend(width.to_be_bytes());
    payload.extend(height.to_be_bytes());
    chunk(*b"ispe", &payload)
}

fn avif(sides: &[(u32, u32)], brand: [u8; 4]) -> Vec<u8> {
    let mut ftyp = brand.to_vec();
    ftyp.extend([0, 0, 0, 0]);
    ftyp.extend(b"mif1miaf");
    let mut head = chunk(*b"ftyp", &ftyp);
    let mut properties = chunk(*b"pixi", &[0, 0, 0, 0, 3, 8, 8, 8]);
    for &(width, height) in sides {
        properties.extend(ispe(width, height));
    }
    let iprp = chunk(*b"iprp", &chunk(*b"ipco", &properties));
    let mut meta = vec![0, 0, 0, 0];
    meta.extend(chunk(*b"hdlr", &[0; 24]));
    meta.extend(iprp);
    head.extend(chunk(*b"meta", &meta));
    head.extend(chunk(*b"mdat", &[0; 8]));
    head
}

/// The bits of the header of a codestream of JPEG XL, the first one lowest.
fn bits(fields: &[(u32, usize)]) -> Vec<u8> {
    let mut out = vec![0_u8; 8];
    let mut at = 0;
    for &(value, count) in fields {
        for bit in 0..count {
            out[at / 8] |= u8::try_from((value >> bit) & 1).expect("a bit") << (at % 8);
            at += 1;
        }
    }
    let mut code = vec![0xff, 0x0a];
    code.extend(out);
    code
}

fn jxl_small(width: u32, height: u32) -> Vec<u8> {
    // small, height/8-1, ratio 0, width/8-1.
    bits(&[(1, 1), (height / 8 - 1, 5), (0, 3), (width / 8 - 1, 5)])
}

fn jxl_large(width: u32, height: u32) -> Vec<u8> {
    // not small, the height in 13 bits, ratio 0, the width in 18 bits.
    bits(&[
        (0, 1),
        (1, 2),
        (height - 1, 13),
        (0, 3),
        (2, 2),
        (width - 1, 18),
    ])
}

fn jxl_ratio(height: u32, ratio: u32) -> Vec<u8> {
    bits(&[(0, 1), (0, 2), (height - 1, 9), (ratio, 3)])
}

fn jxl_in_a_container(code: &[u8], part: bool) -> Vec<u8> {
    let mut head = vec![0, 0, 0, 12, b'J', b'X', b'L', b' ', 13, 10, 0x87, 10];
    head.extend(chunk(*b"ftyp", b"jxl \0\0\0\0jxl "));
    if part {
        let mut payload = vec![0x80, 0, 0, 0];
        payload.extend(code);
        head.extend(chunk(*b"jxlp", &payload));
    } else {
        head.extend(chunk(*b"jxlc", code));
    }
    head
}

// --- The formats ------------------------------------------------------------------

#[test]
fn a_png_says_its_sides_in_its_first_chunk() {
    assert_eq!(size(&png(640, 480)), Some((640, 480)));
    assert_eq!(size(&png(1, 1)), Some((1, 1)));
    assert_eq!(size(&png(16_383, 16_383)), Some((16_383, 16_383)));
}

#[test]
fn a_png_whose_first_chunk_is_not_the_header_says_nothing() {
    let mut head = png(640, 480);
    head[12..16].copy_from_slice(b"tEXt");
    assert_eq!(size(&head), None);
    let mut head = png(640, 480);
    head[11] = 12;
    assert_eq!(size(&head), None);
}

#[test]
fn a_gif_says_its_sides_in_its_screen() {
    assert_eq!(size(&gif(320, 200)), Some((320, 200)));
    assert_eq!(size(b"GIF87a\x10\0\x20\0"), Some((16, 32)));
    assert_eq!(size(b"GIF88a\x10\0\x20\0"), None);
}

#[test]
fn a_jpeg_says_its_sides_in_its_frame_past_the_segments_before_it() {
    assert_eq!(size(&jpeg(1_024, 768, None, false)), Some((1_024, 768)));
    assert_eq!(size(&jpeg(65_535, 1, None, false)), Some((65_535, 1)));
}

#[test]
fn a_jpeg_that_is_turned_is_drawn_with_its_sides_swapped() {
    for little in [false, true] {
        for turn in 1..=4 {
            assert_eq!(
                size(&jpeg(1_024, 768, Some(turn), little)),
                Some((1_024, 768)),
                "{turn} {little}"
            );
        }
        for turn in 5..=8 {
            assert_eq!(
                size(&jpeg(1_024, 768, Some(turn), little)),
                Some((768, 1_024)),
                "{turn} {little}"
            );
        }
        for turn in [0, 9, 300] {
            assert_eq!(
                size(&jpeg(1_024, 768, Some(turn), little)),
                Some((1_024, 768)),
                "{turn} {little}"
            );
        }
    }
}

#[test]
fn a_jpeg_does_not_take_a_table_or_a_marker_without_a_length_for_its_frame() {
    // DHT (c4), DAC (cc) and JPG (c8) are in the range of the frames and are not.
    for marker in [0xc4, 0xc8, 0xcc] {
        let head = [
            0xff, 0xd8, 0xff, marker, 0, 17, 8, 3, 0, 4, 0, 3, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11,
            1,
        ];
        assert_eq!(size(&head), None, "{marker:x}");
    }
    // The other frames are: progressive (c2) and lossless (c3).
    for marker in [0xc1, 0xc2, 0xc3, 0xc9, 0xca] {
        let head = [
            0xff, 0xd8, 0xff, marker, 0, 17, 8, 3, 0, 4, 0, 3, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11,
            1,
        ];
        assert_eq!(size(&head), Some((1_024, 768)), "{marker:x}");
    }
}

#[test]
fn a_jpeg_segment_with_a_length_that_cannot_hold_itself_is_no_picture() {
    for length in [0, 1] {
        let head = [
            0xff, 0xd8, 0xff, 0xc0, 0, length, 8, 0, 20, 0, 30, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11,
            1,
        ];
        assert_eq!(size(&head), None, "{length}");
    }
    // With the length that it has, the same frame is read.
    let head = [
        0xff, 0xd8, 0xff, 0xc0, 0, 17, 8, 0, 20, 0, 30, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1,
    ];
    assert_eq!(size(&head), Some((30, 20)));
}

#[test]
fn a_jpeg_with_fills_and_restarts_between_its_segments_is_read() {
    let head = [
        0xff, 0xd8, 0xff, 0xff, 0xff, 0xd0, 0xff, 0xfe, 0, 4, b'h', b'i', 0xff, 0xc0, 0, 17, 8, 0,
        20, 0, 30, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1,
    ];
    assert_eq!(size(&head), Some((30, 20)));
}

#[test]
fn a_lossy_webp_has_its_sides_in_its_key_frame() {
    assert_eq!(size(&webp_lossy(800, 600)), Some((800, 600)));
    // The two top bits of each side are the scale.
    assert_eq!(
        size(&webp_lossy(0x320 | 0xc000, 0x258 | 0x4000)),
        Some((800, 600))
    );
    let mut head = webp_lossy(800, 600);
    head[23] = 0;
    assert_eq!(size(&head), None);
}

#[test]
fn a_lossless_webp_has_its_sides_less_one() {
    assert_eq!(size(&webp_lossless(800, 600)), Some((800, 600)));
    assert_eq!(size(&webp_lossless(1, 1)), Some((1, 1)));
    assert_eq!(size(&webp_lossless(16_384, 16_384)), Some((16_384, 16_384)));
    let mut head = webp_lossless(800, 600);
    head[20] = 0;
    assert_eq!(size(&head), None);
}

#[test]
fn an_extended_webp_has_the_sides_of_its_canvas() {
    assert_eq!(size(&webp_extended(1_920, 1_080)), Some((1_920, 1_080)));
    assert_eq!(size(&webp_extended(16_777_216, 1)), Some((16_777_216, 1)));
    let mut head = webp_extended(10, 10);
    head[8..12].copy_from_slice(b"WEBX");
    assert_eq!(size(&head), None);
}

#[test]
fn a_bmp_has_its_sides_in_the_header_of_its_image() {
    assert_eq!(size(&bmp(100, 50)), Some((100, 50)));
    // A height below zero is a picture stored from the top.
    assert_eq!(size(&bmp(100, -50)), Some((100, 50)));
    assert_eq!(size(&bmp_old(100, 50)), Some((100, 50)));
    assert_eq!(size(&bmp(-100, 50)), None);
    let mut head = bmp(100, 50);
    head[14..18].copy_from_slice(&7_u32.to_le_bytes());
    assert_eq!(size(&head), None);
}

#[test]
fn an_ico_has_the_sides_of_the_largest_of_its_images() {
    assert_eq!(size(&ico(&[(16, 16)])), Some((16, 16)));
    assert_eq!(size(&ico(&[(16, 16), (48, 48), (32, 32)])), Some((48, 48)));
    // A side of 0 is 256.
    assert_eq!(size(&ico(&[(0, 0), (48, 48)])), Some((256, 256)));
    assert_eq!(size(&ico(&[])), None);
    // A cursor is read like an icon.
    let mut head = ico(&[(32, 32)]);
    head[2] = 2;
    assert_eq!(size(&head), Some((32, 32)));
}

#[test]
fn an_ico_that_counts_more_than_it_holds_is_read_as_far_as_it_goes() {
    let mut head = ico(&[(16, 16), (24, 24)]);
    head[4] = 0xff;
    head[5] = 0xff;
    assert_eq!(size(&head), Some((24, 24)));
}

#[test]
fn an_avif_has_the_sides_of_its_largest_image() {
    assert_eq!(
        size(&avif(&[(4_000, 3_000)], *b"avif")),
        Some((4_000, 3_000))
    );
    assert_eq!(
        size(&avif(&[(160, 120), (4_000, 3_000), (1, 1)], *b"avis")),
        Some((4_000, 3_000))
    );
    // The brand may come after the first.
    let mut head = avif(&[(40, 30)], *b"mif1");
    head[16..20].copy_from_slice(b"avif");
    assert_eq!(size(&head), Some((40, 30)));
    // A HEIC is not an AVIF, and says nothing.
    assert_eq!(size(&avif(&[(40, 30)], *b"heic")), None);
    assert_eq!(size(&avif(&[], *b"avif")), None);
}

#[test]
fn an_avif_that_is_cut_short_says_nothing_and_does_not_hang() {
    let head = avif(&[(4_000, 3_000)], *b"avif");
    for end in 0..head.len() {
        let answer = size(&head[..end]);
        assert!(answer.is_none() || answer == Some((4_000, 3_000)), "{end}");
    }
}

#[test]
fn boxes_that_say_nonsense_end_the_list() {
    // A size of 4 is less than its own header; of 0 is to the end; of 1 has a
    // longer size after it, which here is smaller than the header.
    let mut head = avif(&[(40, 30)], *b"avif");
    head[0..4].copy_from_slice(&4_u32.to_be_bytes());
    assert_eq!(size(&head), None);
    let mut head = avif(&[(40, 30)], *b"avif");
    head[0..4].copy_from_slice(&1_u32.to_be_bytes());
    assert_eq!(size(&head), None);
    // A box that is larger than the head holds what there is of it.
    let mut head = avif(&[(40, 30)], *b"avif");
    let at = head.windows(4).position(|w| w == b"meta").expect("meta") - 4;
    head[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(size(&head), Some((40, 30)));
}

#[test]
fn a_box_with_the_size_zero_goes_to_the_end_of_the_file() {
    let mut head = jxl_in_a_container(&jxl_small(64, 40), false);
    let at = head.windows(4).position(|w| w == b"jxlc").expect("jxlc") - 4;
    head[at..at + 4].copy_from_slice(&0_u32.to_be_bytes());
    assert_eq!(size(&head), Some((64, 40)));
    // The `meta` of an AVIF that is the last box, which says it goes to the end.
    let mut head = avif(&[(40, 30)], *b"avif");
    head.truncate(head.windows(4).position(|w| w == b"mdat").expect("mdat") - 4);
    let at = head.windows(4).position(|w| w == b"meta").expect("meta") - 4;
    head[at..at + 4].copy_from_slice(&0_u32.to_be_bytes());
    assert_eq!(size(&head), Some((40, 30)));
}

#[test]
fn a_jpeg_xl_has_its_sides_in_the_header_of_its_codestream() {
    assert_eq!(size(&jxl_small(64, 40)), Some((64, 40)));
    assert_eq!(size(&jxl_small(256, 8)), Some((256, 8)));
    assert_eq!(size(&jxl_large(4_000, 3_000)), Some((4_000, 3_000)));
    // The width follows the height by a ratio.
    for (ratio, (width, height)) in [
        (1, (90, 90)),
        (2, (108, 90)),
        (3, (120, 90)),
        (4, (135, 90)),
        (5, (160, 90)),
        (6, (112, 90)),
        (7, (180, 90)),
    ] {
        assert_eq!(
            size(&jxl_ratio(height, ratio)),
            Some((width, height)),
            "{ratio}"
        );
    }
}

#[test]
fn a_jpeg_xl_in_a_container_is_read_in_its_codestream_or_in_its_first_part() {
    assert_eq!(
        size(&jxl_in_a_container(&jxl_large(4_000, 3_000), false)),
        Some((4_000, 3_000))
    );
    assert_eq!(
        size(&jxl_in_a_container(&jxl_large(4_000, 3_000), true)),
        Some((4_000, 3_000))
    );
    assert_eq!(size(&jxl_in_a_container(b"", false)), None);
}

#[test]
fn a_jpeg_xl_that_is_cut_short_says_nothing() {
    let head = jxl_large(4_000, 3_000);
    for end in 0..7 {
        assert_eq!(size(&head[..end]), None, "{end}");
    }
}

#[test]
fn an_svg_has_the_sides_that_it_says() {
    let cases: &[(&str, Option<(u32, u32)>)] = &[
        (
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"></svg>"#,
            Some((120, 80)),
        ),
        ("<svg width='120px' height='80px'/>", Some((120, 80))),
        (r#"<svg width="1in" height="0.5in">"#, Some((96, 48))),
        (r#"<svg width="72pt" height="36pt">"#, Some((96, 48))),
        (r#"<svg width="2.54cm" height="25.4mm">"#, Some((96, 96))),
        (r#"<svg width="6pc" height="3pc">"#, Some((96, 48))),
        (r#"<svg width = "120" height = "80" >"#, Some((120, 80))),
        ("<svg\n  width=\"120\"\n  height=\"80\"\n>", Some((120, 80))),
        (r#"<svg viewBox="0 0 24 16">"#, Some((24, 16))),
        (r#"<svg viewBox="0,0,24.4,16.6">"#, Some((24, 17))),
        (
            r#"<svg width="100%" height="100%" viewBox="0 0 24 16">"#,
            Some((24, 16)),
        ),
        (r#"<svg width="48" viewBox="0 0 24 16">"#, Some((48, 32))),
        (r#"<svg height="32" viewBox="0 0 24 16">"#, Some((48, 32))),
        (r#"<svg width="48">"#, None),
        (r#"<svg width="48" height="2em">"#, None),
        (r#"<svg width="0" height="0">"#, None),
        (r#"<svg width="-5" height="5">"#, None),
        (r#"<svg viewBox="0 0 0 16">"#, None),
        (r#"<svg viewBox="0 0 24">"#, None),
        (r#"<svg viewBox="0 0 24 16 9">"#, None),
        (r#"<svg width="nan" height="5">"#, None),
        (r#"<svg width="1e400" height="5">"#, None),
        ("<svg>", None),
        ("<svg", None),
    ];
    for (source, expected) in cases {
        assert_eq!(size(source.as_bytes()), *expected, "{source}");
    }
}

#[test]
fn an_svg_is_found_past_what_comes_before_its_root() {
    let source = "\u{feff}<?xml version=\"1.0\"?>\n<!-- <svg width=\"1\" height=\"1\"> -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\" [ <!ENTITY a \"b>\"> ]>\n<ns0:svg xmlns:ns0=\"http://www.w3.org/2000/svg\" ns0:width=\"1\" width=\"30\" height=\"20\"><rect width=\"1\" height=\"1\"/></ns0:svg>";
    assert_eq!(size(source.as_bytes()), Some((30, 20)));
}

#[test]
fn only_the_root_of_an_svg_is_read_and_only_if_it_is_one() {
    assert_eq!(
        size(br#"<html width="3" height="3"><svg width="5" height="5"></svg></html>"#),
        None
    );
    assert_eq!(size(br#"<g><svg width="5" height="5"></svg></g>"#), None);
    assert_eq!(size(br#"<svgx width="5" height="5">"#), None);
    assert_eq!(size(b"just text"), None);
    // An attribute with a `>` in its value does not end the tag.
    assert_eq!(
        size(br#"<svg title="a>b" width="5" height="6">"#),
        Some((5, 6))
    );
    // A value that is not closed ends the attributes.
    assert_eq!(size(br#"<svg width="5" height="6" title="a"#), Some((5, 6)));
    assert_eq!(size(br#"<svg width="5" title="a"#), None);
}

#[test]
fn an_svg_cut_inside_a_letter_is_read_as_far_as_it_goes() {
    let head = "<svg width=\"5\" height=\"6\" title=\"é".as_bytes();
    assert_eq!(size(&head[..head.len() - 1]), Some((5, 6)));
}

// --- What is not an image, and what is damaged -----------------------------------------

#[test]
fn what_is_not_an_image_says_nothing() {
    for head in [
        &b""[..],
        b"\0",
        b"%PDF-1.7",
        b"<html></html>",
        b"\x7fELF",
        b"\xff",
        b"BM",
        b"GIF8",
        b"RIFF",
    ] {
        assert_eq!(size(head), None, "{head:?}");
    }
}

#[test]
fn a_header_that_says_a_side_of_zero_says_nothing() {
    assert_eq!(size(&png(0, 480)), None);
    assert_eq!(size(&png(640, 0)), None);
    assert_eq!(size(&gif(0, 0)), None);
    assert_eq!(size(&jpeg(0, 10, None, false)), None);
    assert_eq!(size(&bmp(0, 5)), None);
}

#[test]
fn a_header_cut_short_at_any_byte_says_what_it_says_or_nothing() {
    let heads = [
        png(640, 480),
        gif(640, 480),
        jpeg(640, 480, Some(6), true),
        webp_lossy(640, 480),
        webp_lossless(640, 480),
        webp_extended(640, 480),
        bmp(640, 480),
        bmp_old(640, 480),
        avif(&[(640, 480)], *b"avif"),
        jxl_large(640, 480),
        jxl_in_a_container(&jxl_small(64, 48), false),
        br#"<svg width="640" height="480">"#.to_vec(),
    ];
    for head in heads {
        let whole = size(&head);
        assert!(whole.is_some());
        for end in 0..head.len() {
            let cut = size(&head[..end]);
            assert!(cut.is_none() || cut == whole, "{end} of {head:?}: {cut:?}");
        }
    }
}

#[test]
fn bytes_of_any_kind_never_make_it_fail_or_hang() {
    // A run of xorshift, and each file type's first bytes before it.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let starts: [&[u8]; 9] = [
        b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR",
        b"GIF89a",
        b"\xff\xd8\xff\xe1",
        b"RIFF\0\0\0\0WEBPVP8X",
        b"BM\0\0\0\0\0\0\0\0\x36\0\0\0",
        b"\0\0\x01\0",
        b"\0\0\0\x20ftypavif\0\0\0\0",
        b"\xff\x0a",
        b"<svg ",
    ];
    for round in 0..5_000_u64 {
        let mut head = starts[usize::try_from(round % 9).expect("small")].to_vec();
        for _ in 0..next() % 300 {
            head.push(next().to_le_bytes()[0]);
        }
        let _ = size(&head);
    }
}

#[test]
fn a_long_run_of_small_segments_is_read_in_time() {
    // 100,000 empty comments, then nothing: one step each, and it ends.
    let mut head = vec![0xff, 0xd8];
    for _ in 0..100_000 {
        head.extend([0xff, 0xfe, 0, 2]);
    }
    assert_eq!(size(&head), None);
    // And the same of boxes that are empty.
    let mut head = chunk(*b"ftyp", b"avif\0\0\0\0mif1");
    for _ in 0..100_000 {
        head.extend([0, 0, 0, 8, b'f', b'r', b'e', b'e']);
    }
    assert_eq!(size(&head), None);
}

#[test]
fn the_cap_of_pixels_is_the_one_of_the_reader_of_articles() {
    assert_eq!(MAX_IMAGE_PIXELS, 36_000_000);
    // The size is the header's, whatever it is: the cap is the page's.
    assert_eq!(size(&png(16_383, 16_383)), Some((16_383, 16_383)));
    assert!(u64::from(16_383_u32) * u64::from(16_383_u32) > MAX_IMAGE_PIXELS);
}
