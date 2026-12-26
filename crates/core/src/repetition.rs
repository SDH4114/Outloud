/// Finds the point where a decoder got stuck repeating itself.
///
/// If `tokens` ends in the same group of tokens repeated over and over, the count of tokens to keep:
/// everything before the loop plus one copy of the group. `None` when it doesn't.
pub fn loop_cut(tokens: &[u32]) -> Option<usize> {
    const MAX_PERIOD: usize = 24;
    const MIN_TOKENS: usize = 18;
    for period in 1..=MAX_PERIOD {
        // Short groups need more copies: "no no no" is ordinary speech.
        let length = period * MIN_TOKENS.div_ceil(period).max(4);
        let Some(mut start) = tokens.len().checked_sub(length) else { continue };
        if (start + period..tokens.len()).any(|i| tokens[i] != tokens[i - period]) {
            continue;
        }
        while start > 0 && tokens[start - 1] == tokens[start - 1 + period] {
            start -= 1;
        }
        return Some(start + period);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::loop_cut;

    #[test]
    fn cuts_a_loop_to_one_copy() {
        assert_eq!(loop_cut(&[vec![1, 2, 3], [7, 8, 9].repeat(10)].concat()), Some(6));
    }

    #[test]
    fn ordinary_repetition_is_kept() {
        assert_eq!(loop_cut(&[5; 5]), None);
        assert_eq!(loop_cut(&(0..60).collect::<Vec<_>>()), None);
        assert_eq!(loop_cut(&[]), None);
    }
}
