//! Text normalisation and fuzzy matching tuned for OCR noise.

/// Uppercase, keep only A-Z/0-9, and fold common OCR confusions in names.
pub fn norm_alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// Further fold characters OCR commonly confuses (O/0, I/1/L, S/5, B/8, Z/2).
pub fn fold_confusables(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '0' | 'Q' | 'D' => 'O',
            '1' | 'I' | 'L' | '|' | '!' => 'I',
            '5' => 'S',
            '8' => 'B',
            '2' => 'Z',
            '6' => 'G',
            _ => c,
        })
        .collect()
}

/// The death bar's lettering is stylised: its E reads as "f", its I as "l" or 1.
fn fold_bar(s: &str) -> String {
    norm_alnum(s).chars().map(|c| match c { 'F' => 'E', 'L' | '1' => 'I', _ => c }).collect()
}

/// Is this word the death bar's own "ELIMINATED (BY)", however badly it was
/// read ("fliMINATfDBV", "filMlNATfDBV", "fillWINATfDBY")? Then it is nobody's name.
pub fn is_bar_heading(word: &str) -> bool {
    let w = fold_bar(word);
    ["LIMIN", "MINAT", "INATED", "TEDBY", "ATEDB"].iter().any(|k| w.contains(&fold_bar(k))) || norm_alnum(word).contains("NATFD")
}

/// "SELF", as the bar says it when you eliminated yourself ("SfLF").
pub fn is_bar_self(word: &str) -> bool {
    fold_bar(word).replace('5', "S") == fold_bar("SELF")
}

/// How alike a player's name and a name read on the death bar are.
pub fn bar_similarity(name: &str, read: &str) -> f32 {
    let e = |s: &str| s.replace(['f', 'F'], "E");
    name_similarity(name, read).max(name_similarity(&e(name), &e(read)))
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Similarity in 0..1 between two names after normalisation.
/// Most characters a club tag has.
pub const TAG_MAX: usize = 5;

pub fn name_similarity(a: &str, b: &str) -> f32 {
    let a = fold_confusables(&norm_alnum(strip_tag(a)));
    let b = fold_confusables(&norm_alnum(strip_tag(b)));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let sim = |a: &str, b: &str| 1.0 - levenshtein(a, b) as f32 / a.chars().count().max(b.chars().count()) as f32;
    let mut best = sim(&a, &b);
    // OCR often appends junk after a name (a misread "#1234" tag, an icon):
    // also compare against the start of the longer string.
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    if short.len() >= 4 && long.len() > short.len() + 1 {
        for extra in 0..=1 {
            let n = (short.chars().count() + extra).min(long.chars().count());
            let prefix: String = long.chars().take(n).collect();
            best = best.max(sim(short, &prefix) - 0.03);
        }
    }
    // A club tag glued on in front ("ÖÖNUZRPY", "[BLL]NUZRPY"): compare
    // against the end of the longer string too. Only a tag's worth: more
    // in front is another name run into this one ("ZenZ01 Znercj").
    let extra = long.chars().count().saturating_sub(short.chars().count());
    if short.chars().count() >= 5 && (2..=TAG_MAX).contains(&extra) {
        let n = short.chars().count();
        let suffix: String = long.chars().skip(long.chars().count() - n).collect();
        best = best.max(sim(short, &suffix) - 0.05);
    }
    best
}

/// Hue (degrees), saturation and value of an RGB colour.
pub fn hsv(c: [u8; 3]) -> (f32, f32, f32) {
    let r = c[0] as f32 / 255.0;
    let g = c[1] as f32 / 255.0;
    let b = c[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if max == r {
        // Within -1..1: once round when negative (rem_euclid(6.0), 10x its cost).
        let h = (g - b) / d;
        60.0 * if h < 0.0 { h + 6.0 } else { h }
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { d / max };
    (h, s, max)
}

/// Two text colours that are clearly the same team colour.
pub fn same_team_colour(a: [u8; 3], b: [u8; 3]) -> bool {
    let (ha, sa, va) = hsv(a);
    let (hb, sb, vb) = hsv(b);
    if sa < 0.3 || sb < 0.3 || va < 0.35 || vb < 0.35 {
        return false;
    }
    let dh = (ha - hb).abs();
    dh.min(360.0 - dh) < 22.0
}

/// Remove an Embark-style "#1234" discriminator.
pub fn strip_tag(s: &str) -> &str {
    match s.find('#') {
        Some(i) => &s[..i],
        None => s,
    }
}

/// Remove a "#1234" tag including OCR misreads of the "#": "Ä2013",
/// "TT8618", "T*84", "t!797", "Ü8618".
/// A world-HUD distance marker like "23m".
/// Capital I and lowercase l look the same in the game's caps font, so OCR
/// reads "JIZNEKUUJJlTlUMR": in a word otherwise all capitals, l is I.
pub fn caps_l_to_i(word: &str) -> String {
    let caps = word.chars().filter(|c| c.is_uppercase()).count();
    let other_lower = word.chars().any(|c| c.is_lowercase() && c != 'l');
    if caps >= 2 && !other_lower && word.contains('l') {
        word.replace('l', "I")
    } else {
        word.to_string()
    }
}

pub fn is_distance(s: &str) -> bool {
    // "29m", and "30M." with punctuation read around it.
    let s = s.trim_matches(|c: char| !c.is_alphanumeric());
    s.strip_suffix(['m', 'M']).map(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit())).unwrap_or(false)
}

pub fn strip_tag_fuzzy(s: &str) -> String {
    let s = s.trim();
    let chars: Vec<char> = s.chars().collect();
    // A non-ASCII letter (Ä, Å, Ü...) glued to the name followed by a
    // digit-like run is a misread "#1234" even when the digits are misread too
    // ("JUWGÅIS71", "DUMIRZMLZÜ111I").
    if let Some(i) = chars.iter().position(|c| matches!(c, 'Ä' | 'Å' | 'Ü' | 'Ö' | 'ä' | 'å' | 'ü' | 'ö' | '€')) {
        let tail: String = chars[i + 1..].iter().collect();
        let digitish = tail.chars().filter(|c| c.is_ascii_digit() || matches!(c, 'I' | 'l' | '|' | 'S' | 'O' | 'o' | 'B' | 'Z' | '?' | '!')).count();
        if i >= 3 && !tail.is_empty() && tail.chars().count() <= 6 && digitish * 2 >= tail.chars().count() {
            return chars[..i].iter().collect::<String>().trim().to_string();
        }
        if i >= 3 && tail.is_empty() {
            return chars[..i].iter().collect::<String>().trim().to_string();
        }
    }
    // Find a trailing run of 2-4 digits (optionally followed by junk).
    let mut end = chars.len();
    while end > 0 && !chars[end - 1].is_ascii_digit() && !chars[end - 1].is_alphabetic() {
        end -= 1;
    }
    let mut d = end;
    while d > 0 && chars[d - 1].is_ascii_digit() {
        d -= 1;
    }
    let digits = end - d;
    if !(2..=4).contains(&digits) || d == 0 {
        return s.to_string();
    }
    // What precedes the digits must look like a misread "#".
    let mut k = d;
    let mut marker = 0;
    while k > 0 && marker < 2 && matches!(chars[k - 1], 'Ä' | 'Ü' | 'Ö' | 'ä' | 'ü' | 'ö' | '€' | '*' | '!' | 'T' | 't' | '#' | '%' | '&' | '$' | '\'' | '"' | '\u{fffd}') {
        k -= 1;
        marker += 1;
    }
    // "#" is also misread as "W" ("RPIRCUTMEHNW1591"): only trust that with a
    // full four-digit tag.
    if marker == 0 && digits == 4 && d >= 4 && chars[d - 1] == 'W' {
        return chars[..d - 1].iter().collect::<String>().trim().to_string();
    }
    // A two-letter name ("OHT*4770" is OH#4770) only before a whole tag
    // with a symbol for its "#".
    let symbol = chars[k..d].iter().any(|c| !c.is_alphabetic());
    if marker == 0 || k < 2 || (k < 3 && !(symbol && digits == 4)) {
        return s.to_string();
    }
    // A "#" never reads as a capital T (`mark_row_tag`): "M1324" at the end of
    // "Pozapm1324" is the name.
    if chars[k..d].iter().all(|c| matches!(c, 'T' | 't')) {
        return s.to_string();
    }
    chars[..k].iter().collect::<String>().trim().to_string()
}

/// Best similarity of `name` against any contiguous run of 1..=3 words in `words`.
/// Returns (similarity, start_index, end_index_exclusive).
pub fn best_name_match(name: &str, words: &[&str]) -> (f32, usize, usize) {
    let mut best = (0.0f32, 0usize, 0usize);
    for i in 0..words.len() {
        let mut joined = String::new();
        for j in i..(i + 3).min(words.len()) {
            joined.push_str(words[j]);
            let s = name_similarity(name, &joined);
            if s > best.0 {
                best = (s, i, j + 1);
            }
        }
    }
    best
}

/// Parse an integer from OCR text like "12", "$12,500", "1 2", "O" (as 0).
pub fn parse_int(s: &str) -> Option<i64> {
    let t: String = s
        .chars()
        .filter(|c| !matches!(c, ',' | '.' | '$' | ' ' | '\''))
        .map(|c| match c {
            'O' | 'o' | 'D' => '0',
            'l' | 'I' | '|' => '1',
            'S' => '5',
            'B' => '8',
            _ => c,
        })
        .collect();
    if t.is_empty() || t.len() > 9 || !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

/// Parse a scoreboard cell: like `parse_int`, but a lone o/O/D/Q is 0 and a lone
/// l/I/|/i is 1 (Windows OCR reads isolated zeros as the letter o).
pub fn parse_cell(s: &str) -> Option<i64> {
    let t = s.trim();
    match t {
        "o" | "O" | "D" | "Q" | "0" => return Some(0),
        "l" | "I" | "|" | "i" | "1" => return Some(1),
        _ => {}
    }
    if looks_numeric(t) { parse_int(t) } else { None }
}

/// True if a token looks numeric (allowing the OCR confusions parse_int accepts),
/// with at least one real digit, to avoid treating words like "SOLO" as numbers.
pub fn looks_numeric(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_digit()) && parse_int(s).is_some()
}

/// A word of the row-by-row board read without its "#1234", as read (before
/// capitals are evened out). The row reader wipes the dim tag; where it gets
/// through, the board's capitals tell it from the name: a "#" reads as small
/// letters or signs ("SON7837tt6094", "JOÄ4176", "BT_DWHEBKWfl8292"), never as
/// a capital (13 of 13 in 3,715 rows, 20 games 2026-12-04 to 06), so the "T"
/// of SON7837 is the name. A lone l is a capital I.
pub fn cut_row_tag(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let hash = |i: usize| !chars[i].is_ascii_uppercase() && !chars[i].is_ascii_digit() && !matches!(chars[i], '_' | '-' | '.');
    for i in 0..chars.len() {
        let n = if !hash(i) { 0 } else if i + 1 < chars.len() && hash(i + 1) { 2 } else { 1 };
        if n == 0 || (n == 1 && chars[i] == 'l') {
            continue;
        }
        let tail = &chars[i + n..];
        let digits = tail.iter().filter(|c| c.is_ascii_digit()).count();
        let like = tail.iter().filter(|c| c.is_ascii_digit() || matches!(c, 'I' | 'l' | 'S' | 'O' | 'o' | 'B' | 'Z' | '?')).count();
        if (4..=5).contains(&tail.len()) && digits >= 2 && like >= 4.min(tail.len()) {
            return chars[..i].iter().collect();
        }
    }
    s.to_string()
}

/// A word of the whole-screen board read with its "#1234" marked by a "#", as
/// read (before capitals are evened out): the "#" reads as small letters or
/// signs ("HOTGEREREä6425", "SENSENW6t$8751", "DATNUlZATmi76"), one or two in
/// front of the last digits, and never as a capital T: "SCR1132" is that
/// player's name (4,400 such words in 20 games, 2026-12-04 to 06). Nothing
/// that isn't a word in capitals is touched.
pub fn mark_row_tag(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let digits = chars.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    let d = chars.len() - digits;
    let hash = |c: char| !c.is_ascii_uppercase() && !c.is_ascii_digit() && !matches!(c, '_' | '-' | '.');
    if !(1..=4).contains(&digits) || d < 3 || !hash(chars[d - 1]) {
        return s.to_string();
    }
    let two = chars[d - 1].is_ascii() && chars[d - 2].is_ascii() && hash(chars[d - 2]) && chars[d - 2] != 'l';
    // (An l is a capital I, but for the one in "fl".)
    if chars[d - 1] == 'l' && !two {
        return s.to_string();
    }
    let name = &chars[..d - 1 - two as usize];
    let capitals = name.iter().filter(|c| c.is_ascii_uppercase()).count();
    let small = name.iter().filter(|c| c.is_lowercase() && **c != 'l').count();
    // A name of one capital only with the whole tag behind it ("S17tt3814").
    if capitals < if digits == 4 { 1 } else { 2 } || small >= capitals || !a_name(&name.iter().collect::<String>()) {
        return s.to_string();
    }
    name.iter().chain(&['#']).chain(&chars[d..]).collect()
}

/// Built like a player's name: two letters or digits, one of them a letter
/// ("IQ", "S17").
pub fn a_name(s: &str) -> bool {
    s.chars().filter(|c| c.is_alphanumeric()).count() >= 2 && s.chars().any(|c| c.is_alphabetic())
}

/// A name of the whole-screen board read without its "#1234".
pub fn board_name(s: &str) -> String {
    match s.find('#') {
        // One tag to a name: what stands before it stays ("POZAPM1324#1234").
        Some(i) => s[..i].trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.')).trim().to_string(),
        None => cut_board_tag(&strip_tag_fuzzy(s)),
    }
}

/// A TAB board name without the "#1234" the board prints after every name.
/// The board reader wipes that dim tag before reading, but on some frames
/// its "#" and first digits get through ("POGODVB2605"; `mark_row_tag` has
/// marked most). The kill feed and the pop-ups never show the tag. Cut: a
/// "#", then digits; a one-letter misread (B, Ä...) only with a whole
/// four-digit tag, so a name like "Ukner333" stays.
pub fn cut_board_tag(s: &str) -> String {
    let chars: Vec<char> = s.trim().chars().collect();
    let digits = chars.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    let d = chars.len() - digits;
    if digits == 0 || digits > 4 {
        return s.trim().to_string();
    }
    let up = |i: usize| chars[i].to_uppercase().next().unwrap_or(chars[i]);
    let name_ok = |k: usize| chars[..k].iter().filter(|c| c.is_alphanumeric()).count() >= 2;
    let cut = |k: usize| chars[..k].iter().collect::<String>().trim_end_matches(|c: char| !c.is_alphanumeric()).to_string();
    if d >= 1 && chars[d - 1] == '#' && name_ok(d - 1) {
        return cut(d - 1);
    }
    if digits == 4 && d >= 1 && matches!(up(d - 1), 'B' | '*' | 'Ä' | 'Ü' | 'Ö' | '€' | '%' | '&') && name_ok(d - 1) {
        return cut(d - 1);
    }
    s.trim().to_string()
}

#[cfg(test)]
mod board_tag_tests {
    use super::{board_name, cut_board_tag, cut_row_tag, mark_row_tag};

    #[test]
    fn the_row_reader_tells_the_tag_from_a_name_by_its_capitals() {
        for (read, name) in [
            ("SON7837tt6094", "SON7837"),
            ("JOÄ4176", "JO"),
            ("JOt*4176", "JO"),
            ("IQ#7982", "IQ"),
            ("BT_DWHEBKWfl8292", "BT_DWHEBKW"),
            ("BT_DWHEBKWfl8296P", "BT_DWHEBKW"),
            ("ERROATCETCHlMUVä4225", "ERROATCETCHlMUV"),
            ("OGEHKEZLEZRKEHU#0925", "OGEHKEZLEZRKEHU"),
            ("tt6425", ""),
        ] {
            assert_eq!(cut_row_tag(read), name, "{read}");
        }
        for name in ["SON7837", "SON7837ZBJ", "ZEFESUNAS5334", "SIZ_JLOHHU2432", "HETP1279", "CGULT13_1", "ZKAHIWWZUCDF89", "HNEGFTLEFUN585", "XXl2345", "HOTGERERE"] {
            assert_eq!(cut_row_tag(name), name);
        }
    }

    #[test]
    fn the_board_tag_is_cut_at_its_misread_hash() {
        for (read, name) in [
            ("MPVNUtt2", "MPVNU"),
            ("XORPPVLFFJtt517", "XORPPVLFFJ"),
            ("TIRUPIKJOLPEZUfl9667", "TIRUPIKJOLPEZU"),
            ("GILGOZXUSSlRZfl1738", "GILGOZXUSSLRZ"),
            ("GBMBPlSSSß0591", "GBMBPLSSS"),
            ("LAHCF_4tt8618", "LAHCF_4"),
            ("POGODVB2605", "POGODV"),
            ("OZKEBA#0129", "OZKEBA"),
            ("JOtt4176", "JO"),
            ("S17tt3814", "S17"),
            ("S17ä3814", "S17"),
            ("SCR1132", "SCR1132"),
            ("SCR1132Å9014", "SCR1132"),
            ("POZAPM1324#1234", "POZAPM1324"),
        ] {
            assert_eq!(board_name(&mark_row_tag(read).to_uppercase()), name, "{read}");
        }
        for other in ["mekhet8", "3,686", "8:38", "Rf5ULT5", "ROUND2", "XXl2345", "11/1"] {
            assert_eq!(mark_row_tag(other), other);
        }
    }

    #[test]
    fn real_digits_stay() {
        for name in ["ZkahiwwZucdf89", "Dihkxdec90", "Ukner333", "PmaDeda980", "Ruprs19", "OckicluyZY420", "hnegftlefun585", "SenSenw6", "BlofCSDBnuud9", "Mpvnu"] {
            assert_eq!(cut_board_tag(name), name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_death_bars_own_words() {
        for w in ["ELIMINATED", "ELIMINATEDBY", "fliMINATfDBV", "filMlNATfDBV", "fillWINATfDBY", "ELIMINATEDBY:"] {
            assert!(is_bar_heading(w), "{w}");
        }
        for w in ["TrillMoth", "betbeibuwuse1", "Glipek", "HotGerere", "KecuOSniuh", "Unlimited", "Nat", "BY"] {
            assert!(!is_bar_heading(w), "{w}");
        }
        assert!(is_bar_self("SELF") && is_bar_self("SfLF") && !is_bar_self("Selfie") && !is_bar_self("Glipek"));
        // Dec 27, 8:06 PM, 4:34.
        assert!(bar_similarity("betbeibuwuse1", "8fTBf1BXU5f1") >= 0.75);
        assert!(bar_similarity("QeinhScuip", "8fTBf1BXU5f1") < 0.5);
    }

    #[test]
    fn similarity_handles_ocr_noise() {
        assert!(name_similarity("Ranger#1234", "RANGER") > 0.99);
        assert!(name_similarity("ZtillIzzau", "Zti11Izzau") > 0.99);
        assert!(name_similarity("Ranger", "Ronger") >= 0.8);
        assert!(name_similarity("Ranger", "Bobert") < 0.4);
        // Real OCR of "AL-NUGNUDATO#8465" on the scoreboard
        assert!(name_similarity("Al-Nugnudato", "AL-NUGNUDATOt*84") > 0.9);
        assert!(name_similarity("Al-Nugnudato", "Al-Nugaudato") > 0.85);
        assert!(name_similarity("Al-Nugnudato", "ZtilludEnlez") < 0.4);
        assert!(same_team_colour([30, 150, 220], [40, 160, 230]));
        assert_eq!(strip_tag_fuzzy("SIZTOLAÄ2013"), "SIZTOLA");
        assert_eq!(strip_tag_fuzzy("LAHCF_4TT8618"), "LAHCF_4TT8618");
        assert_eq!(strip_tag_fuzzy("AL-NUGNUDATOt*84"), "AL-NUGNUDATO");
        assert_eq!(strip_tag_fuzzy("SNUECFOADLTLT!797"), "SNUECFOADLTL");
        assert_eq!(strip_tag_fuzzy("NTC9VÜ8774"), "NTC9V");
        assert_eq!(strip_tag_fuzzy("Lahcf_4"), "Lahcf_4");
        assert_eq!(strip_tag_fuzzy("Player22"), "Player22");
        assert_eq!(strip_tag_fuzzy("JUWGÅIS71"), "JUWG");
        assert_eq!(strip_tag_fuzzy("DUMIRZMLZÜ111I"), "DUMIRZMLZ");
        assert_eq!(strip_tag_fuzzy("EHUCNACU_ROOPÄ"), "EHUCNACU_ROOP");
        assert!(!same_team_colour([30, 150, 220], [230, 60, 160]));
    }

    #[test]
    fn best_match_spans_split_words() {
        let words = ["xX", "Sniper", "Xx", "[icon]", "Ranger"];
        let (s, i, j) = best_name_match("xXSniperXx", &words);
        assert!(s > 0.99);
        assert_eq!((i, j), (0, 3));
    }

    #[test]
    fn parse_int_variants() {
        assert_eq!(parse_int("$12,500"), Some(12500));
        assert_eq!(parse_int("O"), Some(0));
        assert_eq!(parse_int("1O"), Some(10));
        assert_eq!(parse_int("ELIMS"), None);
        assert!(!looks_numeric("SOLO"));
        assert!(looks_numeric("12"));
        assert_eq!(parse_cell("o"), Some(0));
        assert_eq!(parse_cell("l"), Some(1));
        assert_eq!(parse_cell("1,234"), Some(1234));
        assert_eq!(parse_cell("Ranger"), None);
    }
}

#[cfg(test)]
mod tag_w_tests {
    use super::{board_name, mark_row_tag, strip_tag_fuzzy};
    #[test]
    fn w_misread_tag() {
        assert_eq!(strip_tag_fuzzy("RPIRCUTMEHNW1591"), "RPIRCUTMEHN");
        assert_eq!(strip_tag_fuzzy("PTAC3GOOKW4416"), "PTAC3GOOK");
        assert_eq!(strip_tag_fuzzy("GPOY15"), "GPOY15");
        // Fangwai ranked, 2026-12-01: the name is Ukner333.
        assert_eq!(strip_tag_fuzzy("Ukner333"), "Ukner333");
        assert_eq!(strip_tag_fuzzy("UKNER333"), "UKNER333");
        assert_eq!(board_name(&mark_row_tag("YKODOt2128").to_uppercase()), "YKODO");
        // Galaxy ranked, 2026-12-02: a two-letter name and its tag.
        assert_eq!(strip_tag_fuzzy("OHT*4770"), "OH");
        assert_eq!(strip_tag_fuzzy("OHT133"), "OHT133");
        assert_eq!(strip_tag_fuzzy("OH\u{fffd}4770"), "OH");
        assert!(super::is_distance("23m") && !super::is_distance("iiä") && !super::is_distance("m") && !super::is_distance("Tom"));
        // A lowercase l inside a capitals word is a capital I (same glyph).
        assert_eq!(super::caps_l_to_i("JIZNEKUUJJlTlUMR"), "JIZNEKUUJJITIUMR");
        assert_eq!(super::caps_l_to_i("DAJIOEGJlGlOR"), "DAJIOEGJIGIOR");
        assert_eq!(super::caps_l_to_i("Al-Nugnudato"), "Al-Nugnudato");
        assert_eq!(super::caps_l_to_i("Lippy"), "Lippy");
        // Punctuation read around a marker ("30M. LIPPY").
        assert!(super::is_distance("30M.") && super::is_distance("(29m)"));
    }
}

/// A letter OCR reads in place of a digit ('B' for 8, 'O' for 0...).
pub fn digit_like(c: char) -> Option<char> {
    Some(match c {
        'O' | 'o' | 'D' | 'Q' => '0',
        'I' | 'l' | '|' | 'i' => '1',
        'Z' | 'z' => '2',
        'S' | 's' => '5',
        'G' => '6',
        'B' => '8',
        _ => return None,
    })
}

// ---------------------------------------------------------------- casing
// Display only: names are always matched case-insensitively. The board
// shows every name in capitals; real names are usually mixed case.

/// Letters compared for casing: I, L and 1 fold together, and O and 0 (the
/// same to OCR), everything else as is.
fn casing_key(s: &str) -> String {
    norm_alnum(s)
        .chars()
        .map(|c| match c {
            'I' | '1' => 'L',
            '0' => 'O',
            c => c,
        })
        .collect()
}

/// The display casing of a name (`chosen`, its spelling already settled)
/// from mixed-case reads of it: `(read, weight)`, the weight being how far
/// that kind of read is trusted (killfeed above death screen above chat).
/// A read counts only when its letters are the name's letters; its letters
/// go in, the name's own separators stay ("Ca-lu taluz" gives Ca-lu-taluz
/// for CA-LU-TALUZ). Most reads win; a tie goes to the more trusted kind.
/// With no such read, a name in capitals shows in title case, unless the kill
/// feed, which writes names as they are, had it in capitals (`IN_CAPITALS`).
/// `drawn`: `chosen` is as the board draws it (`crate::drawn`), look-alike
/// letters and all, so a read says nothing about those but their size.
pub fn display_casing(chosen: &str, drawn: bool, reads: &[(String, f32)]) -> String {
    let key = casing_key(chosen);
    let mut votes: Vec<(String, usize, f32)> = Vec::new();
    for (r, w) in reads {
        if !r.chars().any(|c| c.is_lowercase()) || casing_key(r) != key {
            continue;
        }
        let letters: String = r.chars().filter(|c| c.is_alphanumeric()).collect();
        match votes.iter_mut().find(|v| v.0 == letters) {
            Some(v) => { v.1 += 1; v.2 = v.2.max(*w); }
            None => votes.push((letters, 1, *w)),
        }
    }
    if let Some((letters, _, _)) = votes.iter().max_by(|a, b| a.1.cmp(&b.1).then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))) {
        let mut it = letters.chars();
        let mut out = String::with_capacity(chosen.len());
        let mut start = true;
        for c in chosen.chars() {
            if !c.is_alphanumeric() {
                out.push(c);
                start = true;
                continue;
            }
            let r = it.next().unwrap_or(c);
            // Where the two disagree on I or l, the same stroke: a capital I
            // starts a word ("IrRepimzOktcemb", not lrRepimzOktcemb), a
            // lowercase l sits inside one ("rlejudzj", not rIejudzj).
            out.push(match c {
                _ if c.eq_ignore_ascii_case(&r) => r,
                // The read's straight stroke for an L: a small one.
                'L' if drawn => 'l',
                _ if drawn || c.is_ascii_digit() || r.is_ascii_digit() => c,
                _ if start => 'I',
                _ => 'l',
            });
            start = false;
        }
        return out;
    }
    // (Letters that look the same small say nothing.)
    let capitals = |r: &str| r.chars().any(|c| c.is_uppercase() && !"COSUVWXZ".contains(c)) && !r.chars().any(|c| c.is_lowercase());
    if reads.iter().filter(|(r, w)| *w >= KILL_FEED && capitals(r) && casing_key(r) == key).count() >= IN_CAPITALS {
        return chosen.to_string();
    }
    title_case_name(chosen)
}

/// How far a kill-feed read of a name is trusted for its casing (`display_casing`).
pub const KILL_FEED: f32 = 1.0;
/// The kill-feed reads in capitals that make a name one in capitals.
const IN_CAPITALS: usize = 2;

/// A name in capitals, shown in title case: the first letter of each part
/// (after a space, -, _ or .) up, the rest down; a letter after a digit
/// stays down ("XCAZIDAPN162" is Xcazidapn162). A name with any lowercase
/// is left as read. A short run of letters that reads as letters rather
/// than a word ("CFIJ", "DHRL99") stays in capitals.
pub fn title_case_name(s: &str) -> String {
    if s.chars().any(|c| c.is_lowercase()) || !s.chars().any(|c| c.is_alphabetic()) || letter_sequence(s) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut start = true;
    for c in s.chars() {
        if c.is_alphabetic() {
            if start { out.extend(c.to_uppercase()) } else { out.extend(c.to_lowercase()) }
            start = false;
        } else {
            out.push(c);
            start = matches!(c, ' ' | '-' | '_' | '.');
        }
    }
    out
}

/// Four letters or fewer that can't be said as a word: no vowel, or a
/// start or end no English word has ("CFIJ", "DCML", "XQ"). "COLD", "STAN",
/// "OH" and "OWL" read as words.
pub fn letter_sequence(s: &str) -> bool {
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).flat_map(|c| c.to_uppercase()).collect();
    if letters.is_empty() || letters.len() > 4 {
        return false;
    }
    let vowel = |c: &char| matches!(c, 'A' | 'E' | 'I' | 'O' | 'U' | 'Y');
    if !letters.iter().any(vowel) {
        return true;
    }
    let first_v = letters.iter().position(vowel).unwrap();
    let last_v = letters.iter().rposition(vowel).unwrap();
    let onset: String = letters[..first_v].iter().collect();
    let coda: String = letters[last_v + 1..].iter().collect();
    const ONSETS: [&str; 30] = ["BL", "BR", "CH", "CL", "CR", "DR", "DW", "FL", "FR", "GL", "GR", "KN", "KR", "PH", "PL", "PR", "SC", "SH", "SK", "SL", "SM", "SN", "SP", "ST", "SW", "TH", "TR", "TW", "WH", "WR"];
    const CODAS: [&str; 38] = ["CH", "CK", "WL", "WN", "RL", "RF", "CT", "FF", "FT", "GH", "LD", "LF", "LK", "LL", "LM", "LP", "LT", "MB", "MP", "ND", "NG", "NK", "NT", "PT", "RB", "RD", "RK", "RM", "RN", "RT", "SH", "SK", "SP", "SS", "ST", "TH", "XT", "ZZ"];
    let ok_onset = onset.len() <= 1 || ONSETS.contains(&onset.as_str());
    let ok_coda = coda.len() <= 1 || CODAS.contains(&coda.as_str()) || (coda.len() == 2 && coda.ends_with('S'));
    let inner_run = letters[first_v..=last_v].split(|c| vowel(c)).any(|r| r.len() > 2);
    !(ok_onset && ok_coda) || inner_run
}

#[cfg(test)]
mod casing_tests {
    use super::{display_casing, letter_sequence, title_case_name};
    fn reads(r: &[(&str, f32)]) -> Vec<(String, f32)> { r.iter().map(|(s, w)| (s.to_string(), *w)).collect() }

    /// The board draws 1, I, L, 0 and O apart (`crate::drawn`): the reads
    /// give such a name its small letters, never another letter.
    #[test]
    fn a_name_as_drawn_keeps_its_letters() {
        let as_drawn = |n: &str, r: &str| display_casing(n, true, &reads(&[(r, 1.0)]));
        assert_eq!(as_drawn("QaempatIhu_pw", "Qaempatlhu_pw"), "QaempatIhu_pw");
        assert_eq!(as_drawn("IKKORUKM_IT01", "Ikkorukm ITOI"), "Ikkorukm_IT01");
        assert_eq!(as_drawn("LDUCIALV", "IDucialV"), "lDucialV");
        assert_eq!(as_drawn("lonm1k", "lonmlk"), "lonm1k");
        assert_eq!(as_drawn("Sooghadsno34", "Sooghadsn034"), "Sooghadsno34");
        assert_eq!(display_casing("UWE1", true, &[]), "Uwe1");
    }

    /// Board reads only: title case.
    #[test]
    fn all_caps_only_is_title_case() {
        assert_eq!(display_casing("HKOMROZOAH", false, &[]), "Hkomrozoah");
        assert_eq!(display_casing("LIL_NURIRA", false, &reads(&[("LIL_NURIRA", 1.0)])), "Lil_Nurira");
        assert_eq!(title_case_name("CA-LU-TALUZ"), "Ca-Lu-Taluz");
        assert_eq!(title_case_name("SHOCKING RIGS"), "Shocking Rigs");
    }

    /// Nozomi 2026-12-30 21:05: ZHIUM_O_NOMMOH and KMHL7F stand in capitals in the kill
    /// feed. The death screen and one read say too little.
    #[test]
    fn a_name_in_capitals_in_the_kill_feed_stays() {
        assert_eq!(display_casing("ZHIUM_O_NOMMOH", false, &reads(&[("ZHIUM O NOMMOH", 1.0), ("ZHIUM-O_NOMMOH", 1.0)])), "ZHIUM_O_NOMMOH");
        assert_eq!(display_casing("KMHL7F", true, &reads(&[("KMHL7F", 1.0), ("KMHL7F", 1.0)])), "KMHL7F");
        assert_eq!(display_casing("ZHIUM_O_NOMMOH", false, &reads(&[("ZHIUM O NOMMOH", 1.0), ("ZHIUM_O_NOMMOH", 0.8)])), "Zhium_O_Nommoh");
        assert_eq!(display_casing("XOXO", false, &reads(&[("XOXO", 1.0), ("XOXO", 1.0)])), "Xoxo");
        assert_eq!(display_casing("GOOP", false, &reads(&[("GOOP", 1.0), ("GOOP", 1.0), ("Goop", 1.0)])), "Goop");
    }

    /// A mixed-case read gives its exact casing, over the board's
    /// separators: "Ca-lu-taluz" stays as read, never Ca-Lu-Taluz.
    #[test]
    fn mixed_case_read_wins() {
        assert_eq!(display_casing("CA-LU-TALUZ", false, &reads(&[("Ca-lu-taluz", 1.0)])), "Ca-lu-taluz");
        assert_eq!(display_casing("CA-LU-TALUZ", false, &reads(&[("Ca-lu taluz", 1.0)])), "Ca-lu-taluz");
        assert_eq!(display_casing("JJJDAHOK130JJJ", false, &reads(&[("Jjjdahok130jjJ", 1.0)])), "Jjjdahok130jjJ");
        // I and l are the same stroke: the read's letter wins.
        assert_eq!(display_casing("RIEJUDZJ.TIPC", false, &reads(&[("rlejudzj.tipc", 1.0)])), "rlejudzj.tipc");
        // A misread l starting the name doesn't undo the capital I.
        assert_eq!(display_casing("IrRepimzOktcemb", false, &reads(&[("lrRepimzOktcemb", 1.0)])), "IrRepimzOktcemb");
        assert_eq!(display_casing("IRREPIMZOKTCEMB", false, &reads(&[("lrRepimzOktcemb", 1.0)])), "IrRepimzOktcemb");
        // A read of some other name gives nothing.
        assert_eq!(display_casing("GOOP", false, &reads(&[("Goober", 1.0)])), "Goop");
    }

    /// Most reads win; a tie goes to the more trusted kind of read.
    #[test]
    fn conflicting_casings() {
        assert_eq!(display_casing("YACLOTH", false, &reads(&[("yacLoth", 1.0), ("yacLoth", 1.0), ("YacLoth", 0.5)])), "yacLoth");
        assert_eq!(display_casing("YACLOTH", false, &reads(&[("YacLoth", 0.5), ("yacLoth", 1.0)])), "yacLoth");
        assert_eq!(display_casing("YACLOTH", false, &reads(&[("YacLoth", 0.8), ("Yacloth", 0.5)])), "YacLoth");
    }

    /// Separators and digits: a part starts after - _ . or a space, never
    /// after a digit; a name with no letters is left alone.
    #[test]
    fn separators_and_digits() {
        assert_eq!(title_case_name("XCAZIDAPN162"), "Xcazidapn162");
        assert_eq!(title_case_name("_CA-LU-TALUZ"), "_Ca-Lu-Taluz");
        assert_eq!(title_case_name("ONII_GOWF"), "Onii_Gowf");
        assert_eq!(title_case_name("RLEJUDZJ.TIPC"), "Rlejudzj.Tipc");
        assert_eq!(title_case_name("2SMUVNO"), "2smuvno");
        assert_eq!(title_case_name("464"), "464");
        assert_eq!(title_case_name("Al-Nugnudato"), "Al-Nugnudato");
    }

    /// Short reads with no casing that are letters, not a word, stay capitals.
    #[test]
    fn short_letter_runs_stay_capitals() {
        for s in ["CFIJ", "DHRL99", "XQ", "BB", "LRG", "TTV"] {
            assert!(letter_sequence(s), "{s}");
            assert_eq!(display_casing(s, false, &[]), s);
        }
        for (s, t) in [("COLD", "Cold"), ("STAN", "Stan"), ("OH", "Oh"), ("OWL", "Owl"), ("GOOP", "Goop"), ("BEAR", "Bear"), ("ZEAL", "Zeal")] {
            assert!(!letter_sequence(s), "{s}");
            assert_eq!(display_casing(s, false, &[]), t);
        }
    }
}
