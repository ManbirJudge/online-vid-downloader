use std::{fs, path::PathBuf};

use crate::error::AppRes;

// --- progress bar
// pub(crate) struct ProgBarStyle {
//     cap: char,
//     filled: char,
//     empty: char
// }
// 
// impl Default for ProgBarStyle {
//     fn default() -> Self {
//         Self {
//             cap: '|',
//             filled: '█',
//             empty: '░'
//         }
//     }
// }
// 
// pub(crate) fn get_prog_bar(width: usize, prog: f32, style: Option<ProgBarStyle>) -> String {
//     let style = match style {
//         Some(s) => s,
//         None => ProgBarStyle::default()
//     };
//     let prog = prog.clamp(0., 1.);
// 
//     let filled_len = (width as f32 * prog).round() as usize;
//     let empty_len = width - filled_len;
// 
//     let filled: String = std::iter::repeat(style.filled).take(filled_len).collect();
//     let empty : String = std::iter::repeat(style.empty).take(empty_len).collect();
// 
//     format!("{}{filled}{empty}{}", style.cap, style.cap)
// }

// --- temporary files
const TMP_DIR_NAME: &str = "tmp";

pub(crate) fn create_tmp_dir() -> AppRes<PathBuf> {
    let tmp_dir_path = PathBuf::from(TMP_DIR_NAME);
    if tmp_dir_path.exists() {
        if tmp_dir_path.is_dir() {
            fs::remove_dir_all(&tmp_dir_path)?;
        } else {
            fs::remove_file(&tmp_dir_path)?;
        }
    }
    fs::create_dir(&tmp_dir_path)?;
    Ok(tmp_dir_path)
}