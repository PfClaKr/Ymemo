//! Where the caret goes when another device's edit replaces the text under it. Slint keeps
//! it at the same byte, so a line that grew above left it in the middle of some other word.

/// The byte of `new` that stands where byte `at` of `old` stood: the same place in the same
/// line, wherever that line went.
pub(super) fn moved_caret(old: &str, new: &str, at: usize) -> usize {
    let at = floor_boundary(old, at);
    let (a, b): (Vec<&str>, Vec<&str>) = (old.split('\n').collect(), new.split('\n').collect());
    let line = old[..at].matches('\n').count();
    let col = at - old[..at].rfind('\n').map_or(0, |i| i + 1);
    let start = |lines: &[&str], n: usize| lines[..n].iter().map(|l| l.len() + 1).sum::<usize>();

    let shorter = a.len().min(b.len());
    let head = (0..shorter).take_while(|i| a[*i] == b[*i]).count();
    if line < head {
        return at;
    }
    let tail = (0..shorter - head).take_while(|i| a[a.len() - 1 - i] == b[b.len() - 1 - i]).count();
    if line >= a.len() - tail {
        return new.len() - (old.len() - at);
    }
    // Among the lines that changed: the line itself if it only moved, else the one that took
    // its place, else the stretch as a whole.
    let there = (head..b.len() - tail).filter(|j| b[*j] == a[line]).min_by_key(|j| j.abs_diff(line));
    if let Some(j) = there {
        return start(&b, j) + col;
    }
    if a.len() == b.len() {
        return start(&b, line) + within(a[line], b[line], col);
    }
    let from = start(&a, head);
    let (was, now) = (a[head..a.len() - tail].join("\n"), b[head..b.len() - tail].join("\n"));
    (from + within(&was, &now, at - from)).min(new.len())
}

/// [`moved_caret`] for one stretch replaced by another: what they share at either end stays.
fn within(old: &str, new: &str, at: usize) -> usize {
    let same = |(a, b): &(char, char)| a == b;
    let head: usize = old.chars().zip(new.chars()).take_while(same).map(|(c, _)| c.len_utf8()).sum();
    if at <= head {
        return at;
    }
    let ends = old[head..].chars().rev().zip(new[head..].chars().rev());
    let tail: usize = ends.take_while(same).map(|(c, _)| c.len_utf8()).sum();
    if at >= old.len() - tail {
        return new.len() - (old.len() - at);
    }
    floor_boundary(new, at.min(new.len() - tail))
}

fn floor_boundary(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    (0..=at).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` marks the caret in both.
    fn check(old: &str, new: &str) {
        let at = old.find('|').unwrap();
        let (old, want) = (old.replace('|', ""), new.replace('|', ""));
        let got = moved_caret(&old, &want, at);
        assert_eq!(format!("{}|{}", &want[..got], &want[got..]), new);
    }

    #[test]
    fn the_caret_stays_with_its_words() {
        check("첫 줄\n둘째|\n셋째", "다른 첫 줄\n둘째|\n셋째");
        check("one\ntwo|", "zero\none\ntwo|");
        check("one|\ntwo", "one|\ntwo\nthree");
        check("one\n|", "one more\n|");
        // Changed above and below at once, and in the line itself.
        check("a\nb|\nc", "a 1\nb|\nc 2");
        check("a\nkeep th|is\nc", "a 1\nnow keep th|is\nc 2");
        check("a\nb|\nc", "x\ny\nb|\nz");
        // Gone: where it was.
        check("a\ngone|\nc", "a\n|c");
        check("가나|다", "가|");
        check("|", "|new");
    }

    /// Whatever the two texts, the answer is a place in the new one.
    #[test]
    fn any_two_texts_give_a_place_between_letters() {
        let texts = ["", "\n", "가", "가\n", "a\n\nb", "감\n가나\n\n끝", "\n\n가\n감", "b\na\nb\na"];
        for old in texts {
            for new in texts {
                for at in 0..=old.len() {
                    assert!(new.is_char_boundary(moved_caret(old, new, at)), "{old:?} {new:?} {at}");
                }
            }
        }
    }
}
