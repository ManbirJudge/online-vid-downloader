mod error;
mod utils;

use std::env;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::fs::{self, File};
use std::io::{self, Write, BufReader, BufWriter};
use std::process::{Command, Stdio};
use std::path::PathBuf;

use reqwest::Client;
use reqwest::header::{HeaderMap, HeaderValue};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use m3u8_rs::Playlist;
use url::Url;

use crate::error::{AppErr, AppRes};
use crate::utils::{get_prog_bar};

const OUTPUT_FILENAME: &str = "Downloaded.mp4";
const N_PARALLEL_DOWNLOADS: usize = 12;
const TMP_DIR_NAME: &str = "tmp";

fn create_tmp_dir() -> AppRes<PathBuf> {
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

async fn download_hls_vid(
    url: &str,
    n_parallel_downloads: usize,
    out_file_path: Option<String>,
    referer: Option<String>
) -> AppRes<()> {
    let Ok(url) = Url::parse(url) else {
        return Err(AppErr::User(String::from("Invalid URL.")));
    };

    let referer = referer.unwrap_or(String::new());

    let mut def_headers = HeaderMap::new();
    def_headers.insert("Referer", HeaderValue::from_str(referer.as_str()).unwrap());

    let client = Arc::new(Client::builder()
        .default_headers(def_headers)
        .build()?);
    let tmp_dir_path = create_tmp_dir()?;

    // ---
    println!("> Downloading and parsing M3U8 ...");

    let resp = client.get(url.as_str())
        .send().await?
        .bytes().await?;
    
    let playlist = m3u8_rs::parse_playlist_res(&resp)?;
    let playlist = match playlist {
        Playlist::MediaPlaylist(p) => p,
        _ => return Err(AppErr::User(String::from("Media playlist is required.")))
    };

    // ---
    println!("> Starting download ..."); 
    
    let mut has_init_file = false;
    if let Some(first_seg) = playlist.segments.first() {
        if let Some(map) = &first_seg.map {
            let init_url = url.join(&map.uri)?;
            let init_path = tmp_dir_path.join("init.mp4");

            let resp = client.get(init_url)
                .send().await?
                .bytes().await?;
            
            let mut file = File::create(&init_path)?;
            file.write_all(&resp)?;
            
            has_init_file = true;
        }
    }

    print!("{} {}%", get_prog_bar(40, 0., None), 0i32);

    let ext = if has_init_file { "m4s" } else { "ts" };
    
    let mut set = JoinSet::new();
    let sem = Arc::new(Semaphore::new(n_parallel_downloads));

    let n_chunks_ = playlist.segments.len();
    let n_chunks_downloaded_ = Arc::new(AtomicUsize::new(0));

    for (i, segment) in playlist.segments.iter().enumerate() {
        let client = Arc::clone(&client);
        let sem = Arc::clone(&sem);
        let n_chunks_downloaded_ = Arc::clone(&n_chunks_downloaded_);

        let ts_url = url.join(&segment.uri)?;
        
        let ts_filename = format!("seg{:04}.{}", i, ext);
        let ts_path = tmp_dir_path.join(&ts_filename);
        
        set.spawn(async move {
            let _permit = sem.acquire().await.unwrap();

            let resp = client.get(ts_url)
                .send().await?
                .bytes().await?;

            let mut file = File::create(&ts_path)?;
            file.write_all(&resp)?;

            n_chunks_downloaded_.fetch_add(1, Ordering::SeqCst);

            Ok::<_, AppErr>((i, ts_filename))
        });
    }
    
    let mut downloaded_files = Vec::new();
    while let Some(res) = set.join_next().await {
        let prog_ = n_chunks_downloaded_.load(Ordering::SeqCst) as f32 / n_chunks_ as f32;
        print!("\r{} {}%", get_prog_bar(40, prog_, None), (prog_ * 100.).floor() as i32);
        std::io::stdout().flush()?;

        downloaded_files.push(res??);
    }
    print!("\n");

    // ---
    println!("> Concatenating ...");

    downloaded_files.sort_by_key(|k| k.0);

    let concat_file_path = tmp_dir_path.join("concat.mp4");
    let concat_file = File::create(&concat_file_path)?;

    let mut writer = BufWriter::new(concat_file);
    if has_init_file {
        let src_file = File::open(tmp_dir_path.join("init.mp4"))?;
        let mut reader = BufReader::new(src_file);

        io::copy(&mut reader, &mut writer)?;
    }
    for (_, filename) in downloaded_files {
        let src_file = File::open(tmp_dir_path.join(filename))?;
        let mut reader = BufReader::new(src_file);

        io::copy(&mut reader, &mut writer)?;
    }

    writer.flush()?;

    // ---
    println!("> Starting remux ...");

    let concat_file_path_str = concat_file_path.to_str().unwrap();
    let out_file_path = out_file_path.unwrap_or(
        url.path_segments()
            .and_then(|segs| segs.filter(|seg| !seg.is_empty()).last())
            .map_or(String::from(OUTPUT_FILENAME), |x| format!("{x}.mp4"))
    );

    if PathBuf::from(out_file_path.as_str()).exists() {
        println!("File with same name already exists. Removing it.");
        fs::remove_file(&out_file_path)?;
    }
    
    let mut cmd = Command::new("ffmpeg");
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    cmd.arg("-i").arg(concat_file_path_str).arg("-c").arg("copy");
    if has_init_file {
        cmd.arg("-movflags").arg("+faststart");
    }
    cmd.arg(out_file_path);
    
    println!("Command: {:?}", cmd);
    let stat = cmd.status()?;

    if !stat.success() {
        return Err(AppErr::Other(String::from("FFmpeg failed.")));
    }
    
    // ---
    println!("> Cleaning ...");

    fs::remove_dir_all(&tmp_dir_path)?;
    
    Ok(())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().collect();
    let n_args = args.len();
    if n_args < 2 {
        println!("Usage: {} <url> [options]", args[0]);
        println!("-n\t: Number of parallel downloads. Default: {}", N_PARALLEL_DOWNLOADS);
        println!("-o\t: Output file name. Default: from URL or \'{}\'", OUTPUT_FILENAME);
        println!("-r\t: Referer header for requests. Useful if server filters requests based on it. Default: \'\'");
    }

    let url = &args[1];
    let mut n_parallel_downloads = N_PARALLEL_DOWNLOADS;
    let mut out_file_path: Option<String> = None;
    let mut referer: Option<String> = None;

    let mut i = 2;
    while i < n_args {
        match args[i].as_str() {
            "-n" => {
                n_parallel_downloads = args.get(i + 1).expect("No value for -n").parse::<usize>().expect("Invalid value for -n");
                i += 2;
            }
            "-o" => {
                out_file_path = Some(args.get(i + 1).expect("No value for -n").clone());
                i += 2;
            }
            "-r" => {
                referer = Some(args.get(i + 1).expect("No value for -r").clone());
                i += 2;
            }
            _ => { i += 1; }
        }
    }

    if let Err(err) = download_hls_vid(
        url,
        n_parallel_downloads,
        out_file_path,
        referer
    ).await {
        println!("Error: {}", err);
    } else {
        println!("# DONE!");
    }
}
