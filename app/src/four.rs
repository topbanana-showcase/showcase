//! Four numbers worked out in one step (SSE, which every 64-bit PC has): a
//! pixel's blue, green, red and the fourth, unused one. The compiler doesn't
//! find this by itself in the code that makes the reader's pictures. Each step
//! rounds as the plain f32 one does, so the pictures are the same.
#![allow(unused_unsafe)]

use std::arch::x86_64::*;

pub type Four = __m128;

pub fn four(v: [f32; 4]) -> Four {
    unsafe { _mm_loadu_ps(v.as_ptr()) }
}

pub fn pixel(p: [u8; 4]) -> Four {
    unsafe {
        let none = _mm_setzero_si128();
        _mm_cvtepi32_ps(_mm_unpacklo_epi16(_mm_unpacklo_epi8(_mm_cvtsi32_si128(i32::from_le_bytes(p)), none), none))
    }
}

/// `a * (1 - f) + b * f`: the way `f` from `a` to `b`.
pub fn between(a: Four, b: Four, f: f32) -> Four {
    unsafe { _mm_add_ps(_mm_mul_ps(a, _mm_set1_ps(1.0 - f)), _mm_mul_ps(b, _mm_set1_ps(f))) }
}

/// `(v - mid) * by + mid`.
pub fn stretched(v: Four, mid: f32, by: f32) -> Four {
    unsafe { _mm_add_ps(_mm_mul_ps(_mm_sub_ps(v, _mm_set1_ps(mid)), _mm_set1_ps(by)), _mm_set1_ps(mid)) }
}

/// `v + more - less`.
pub fn tinted(v: f32, more: Four, less: Four) -> Four {
    unsafe { _mm_sub_ps(_mm_add_ps(_mm_set1_ps(v), more), less) }
}

/// Four pixels as bytes: cut to 0..255, the part after the point dropped (as
/// `as u8` does), the fourth of each full.
pub fn bytes(v: [Four; 4]) -> [u8; 16] {
    unsafe {
        let [a, b, c, d] = v.map(|v| _mm_cvttps_epi32(_mm_min_ps(_mm_max_ps(v, _mm_setzero_ps()), _mm_set1_ps(255.0))));
        let all = _mm_packus_epi16(_mm_packs_epi32(a, b), _mm_packs_epi32(c, d));
        let mut out = [0u8; 16];
        _mm_storeu_si128(out.as_mut_ptr().cast(), _mm_or_si128(all, _mm_set1_epi32(0xff00_0000u32 as i32)));
        out
    }
}
