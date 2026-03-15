pub(crate) struct ProgBarStyle {
    cap: char,
    filled: char,
    empty: char
}

impl Default for ProgBarStyle {
    fn default() -> Self {
        Self {
            cap: '|',
            filled: '█',
            empty: '░'
        }
    }
}

pub(crate) fn get_prog_bar(width: usize, prog: f32, style: Option<ProgBarStyle>) -> String {
    let style = match style {
        Some(s) => s,
        None => ProgBarStyle::default()
    };
    let prog = prog.clamp(0., 1.);

    let filled_len = (width as f32 * prog).round() as usize;
    let empty_len = width - filled_len;

    let filled: String = std::iter::repeat(style.filled).take(filled_len).collect();
    let empty : String = std::iter::repeat(style.empty).take(empty_len).collect();

    format!("{}{filled}{empty}{}", style.cap, style.cap)
}

