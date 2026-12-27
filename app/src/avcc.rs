//! An MP4's decoder setup (the avcC box: H.264's SPS and PPS), and putting it
//! right when it isn't what the encoder really used.
//!
//! Media Foundation's MP4 writer takes the setup the encoder *reports* and
//! drops the one it sends along with its key frames. On an AMD card the two
//! differed: normal frames, but nothing could decode them. Only used there
//! (`encoder_hw::Tuning::watch`), with what `sink_tap` saw the encoder send.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};

const SPS: u8 = 7;
const PPS: u8 = 8;

/// What kind of NAL unit this is (5 key frame, 1 other frame, 7 SPS, 8 PPS).
pub fn kind(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |b| b & 0x1f)
}

/// The NAL units of an encoder's frame: behind start codes, or each behind
/// its length in 4 bytes.
pub fn units(frame: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    if frame.starts_with(&[0, 0, 1]) || frame.starts_with(&[0, 0, 0, 1]) {
        let starts: Vec<usize> = frame.windows(3).enumerate().filter(|(_, w)| w == &[0, 0, 1]).map(|(i, _)| i + 3).collect();
        for (k, &s) in starts.iter().enumerate() {
            let mut e = starts.get(k + 1).map_or(frame.len(), |n| n - 3);
            // Zeros at the end belong to the next start code.
            while e > s && frame[e - 1] == 0 {
                e -= 1;
            }
            if e > s {
                out.push(&frame[s..e]);
            }
        }
    } else {
        let mut rest = frame;
        while let Some((len, more)) = rest.split_first_chunk::<4>() {
            let n = u32::from_be_bytes(*len) as usize;
            if n == 0 || n > more.len() {
                break;
            }
            out.push(&more[..n]);
            rest = &more[n..];
        }
    }
    out
}

/// A box in a buffer: its name, where it starts, where its content starts,
/// and where it ends.
struct Span {
    name: [u8; 4],
    start: usize,
    body: usize,
    end: usize,
}

fn spans(b: &[u8]) -> Vec<Span> {
    let (mut out, mut i) = (Vec::new(), 0);
    while let Some(head) = b.get(i..i + 8) {
        let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if size < 8 || i + size > b.len() {
            break;
        }
        out.push(Span { name: [head[4], head[5], head[6], head[7]], start: i, body: i + 8, end: i + size });
        i += size;
    }
    out
}

/// Where the avcC box is inside the `moov` content: each box on the way with
/// the bytes of its own fields before the boxes in it.
const WAY: [(&[u8; 4], usize); 7] = [(b"trak", 0), (b"mdia", 0), (b"minf", 0), (b"stbl", 0), (b"stsd", 8), (b"avc1", 78), (b"avcC", 0)];

/// The content of `body` with the avcC box down the `way` replaced by what
/// `new` makes of it; None if there's none, or `new` leaves it.
fn replaced(body: &[u8], fields: usize, way: &[(&[u8; 4], usize)], new: &dyn Fn(&[u8]) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let Some(((name, own), way)) = way.split_first() else { return new(body) };
    let inner = body.get(fields..)?;
    // The sound's track has no avc1: the search goes on to the next one.
    spans(inner).iter().filter(|s| s.name == **name).find_map(|s| {
        let made = replaced(&inner[s.body..s.end], *own, way, new)?;
        let mut out = body[..fields + s.start].to_vec();
        out.extend(u32::try_from(made.len() + 8).ok()?.to_be_bytes());
        out.extend(s.name);
        out.extend(made);
        out.extend(&inner[s.end..]);
        Some(out)
    })
}

/// The SPS and PPS units in an avcC box.
fn sets(avcc: &[u8]) -> Option<(Vec<Vec<u8>>, Vec<Vec<u8>>)> {
    let mut at = 5;
    let mut some = |mask: u8| {
        let n = avcc.get(at)? & mask;
        at += 1;
        (0..n)
            .map(|_| {
                let len = u16::from_be_bytes([*avcc.get(at)?, *avcc.get(at + 1)?]) as usize;
                at += 2 + len;
                avcc.get(at - len..at).map(<[u8]>::to_vec)
            })
            .collect::<Option<Vec<_>>>()
    };
    Some((some(0x1f)?, some(0xff)?))
}

/// An avcC box of these units, keeping `was`'s frame layout.
fn build(was: &[u8], sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Option<Vec<u8>> {
    let first = sps.first().filter(|s| s.len() >= 4)?;
    let mut b = vec![1, first[1], first[2], first[3], *was.get(4)?, 0xe0 | u8::try_from(sps.len()).ok().filter(|n| *n < 32)?];
    for s in sps {
        b.extend(u16::try_from(s.len()).ok()?.to_be_bytes());
        b.extend(s);
    }
    b.push(u8::try_from(pps.len()).ok()?);
    for p in pps {
        b.extend(u16::try_from(p.len()).ok()?.to_be_bytes());
        b.extend(p);
    }
    // The High profiles say their colour format too: ours is always 4:2:0, 8 bits.
    if matches!(first[1], 100 | 110 | 122 | 244) {
        b.extend([0xfd, 0xf8, 0xf8, 0]);
    }
    Some(b)
}

/// The `moov` content with the units the encoder `sent` as its setup; None
/// if that's what it has already.
fn corrected(moov: &[u8], sent: &[Vec<u8>]) -> Option<Vec<u8>> {
    let of = |k: u8| sent.iter().filter(|u| kind(u) == k).cloned().collect::<Vec<_>>();
    let (sps, pps) = (of(SPS), of(PPS));
    if sps.is_empty() || pps.is_empty() {
        return None;
    }
    replaced(moov, 0, &WAY, &|was| if sets(was).is_some_and(|s| s == (sps.clone(), pps.clone())) { None } else { build(was, &sps, &pps) })
}

/// Makes a finished file's setup the one its encoder really `sent`. True if
/// it had another. Only the index at the file's end is written again (where
/// Media Foundation puts it), never the video.
pub fn correct(path: &Path, sent: &[Vec<u8>]) -> Result<bool> {
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    let len = f.metadata()?.len();
    let (mut pos, mut last) = (0u64, None);
    while pos + 8 <= len {
        let mut h = [0u8; 16];
        f.seek(SeekFrom::Start(pos))?;
        f.read_exact(&mut h[..8])?;
        let size = match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) {
            0 => len - pos,
            1 => {
                f.read_exact(&mut h[8..])?;
                u64::from_be_bytes(h[8..].try_into()?)
            }
            n => n as u64,
        };
        if size < 8 || size > len - pos {
            bail!("a broken box at {pos}");
        }
        last = Some((h, pos, size));
        pos += size;
    }
    let (_, at, size) = last.filter(|(h, _, size)| &h[4..8] == b"moov" && *size < 64 << 20 && h[..4] != [0, 0, 0, 1]).context("the index isn't at the file's end")?;
    let mut moov = vec![0u8; size as usize - 8];
    f.seek(SeekFrom::Start(at + 8))?;
    f.read_exact(&mut moov)?;
    let Some(new) = corrected(&moov, sent) else { return Ok(false) };
    let mut out = u32::try_from(new.len() + 8)?.to_be_bytes().to_vec();
    out.extend(b"moov");
    out.extend(new);
    f.seek(SeekFrom::Start(at))?;
    f.write_all(&out)?;
    f.set_len(at + out.len() as u64)?;
    Ok(true)
}

/// The SPS and PPS in a file's avcC box, and its video frames, for tests.
#[cfg(test)]
pub(crate) fn setup_of(path: &Path) -> Vec<Vec<u8>> {
    let b = std::fs::read(path).unwrap();
    let at = b.windows(4).rposition(|w| w == b"avcC").unwrap();
    let (sps, pps) = sets(&b[at + 4..]).unwrap();
    [sps, pps].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_frame_into_its_units() {
        let start_codes = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 4, 5];
        assert_eq!(units(&start_codes), [&[0x67u8, 1, 2][..], &[0x68, 3], &[0x65, 4, 5]]);
        let lengths = [0, 0, 0, 2, 0x09, 0x30, 0, 0, 0, 3, 0x41, 8, 9];
        assert_eq!(units(&lengths), [&[0x09u8, 0x30][..], &[0x41, 8, 9]]);
        assert!(units(&[]).is_empty() && units(&[0, 0, 0, 9, 1]).is_empty());
    }

    fn boxed(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat()
    }

    /// An index with a sound track first, and other boxes around the avcC.
    fn index(avcc: &[u8]) -> Vec<u8> {
        let around = |inner: Vec<u8>| [boxed(b"xxxx", &[1, 2]), inner, boxed(b"yyyy", &[3])].concat();
        let track = |entry: Vec<u8>| {
            let stsd = boxed(b"stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &entry].concat());
            boxed(b"trak", &around(boxed(b"mdia", &around(boxed(b"minf", &around(boxed(b"stbl", &around(stsd))))))))
        };
        let avc1 = boxed(b"avc1", &[&[7u8; 78][..], &around(boxed(b"avcC", avcc))].concat());
        [boxed(b"mvhd", &[9; 10]), track(boxed(b"mp4a", &[5; 40])), track(avc1)].concat()
    }

    #[test]
    fn only_a_setup_the_encoder_did_not_use_is_replaced() {
        let (sps, pps) = (vec![0x67, 66, 0xc0, 40, 1, 2, 3], vec![0x68, 4]);
        let wrong = build(&[1, 77, 0, 40, 0xff], &[vec![0x67, 77, 0x40, 40, 9]], &[vec![0x68, 8, 8]]).unwrap();
        let right = build(&wrong, &[sps.clone()], &[pps.clone()]).unwrap();
        assert_eq!(sets(&right).unwrap(), (vec![sps.clone()], vec![pps.clone()]));
        let sent = [sps.clone(), pps.clone()];
        assert_eq!(corrected(&index(&wrong), &sent), Some(index(&right)));
        assert_eq!(corrected(&index(&right), &sent), None);
        // The encoder sent none, or half of it: nothing to go by.
        assert_eq!(corrected(&index(&wrong), &[]), None);
        assert_eq!(corrected(&index(&wrong), &[sps]), None);
        assert_eq!(corrected(b"rubbish", &sent), None);
    }
}
