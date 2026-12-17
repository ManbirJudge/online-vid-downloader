mod error;
mod utils;
mod encryption;
mod progress;

use std::sync::Arc;
// use std::sync::atomic::{AtomicUsize, Ordering};
use std::fs::{self, File};
use std::io::{self, Write, BufReader, BufWriter};
use std::process::{Command, Stdio};
use std::path::PathBuf;
use std::time::Duration;

use indicatif::HumanBytes;
use reqwest::Client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use m3u8_rs::Playlist;
use tokio::time;
use url::Url;
use clap::Parser;

use crate::encryption::{decrypt_aes128_cbc, get_nearest_value, new_shared_key_cache};
use crate::error::{AppErr, AppRes};
use crate::progress::ChunkBar;
use crate::utils::{create_tmp_dir};

const OUTPUT_FILENAME: &str = "downloaded.mp4";

async fn download_hls_vid(
    url: &str,
    n_parallel_downloads: usize,
    out_file_path: Option<String>,
    headers_file_path: Option<String>,
    max_tries: usize,
    retry_delay: Duration
) -> AppRes<()> {
    // url
    let Ok(mut url) = Url::parse(url) else {
        return Err(AppErr::User(String::from("Invalid URL.")));
    };

    // headers
    let mut headers = HeaderMap::new();
    
    headers.insert("User-Agent", HeaderValue::from_str("Mozilla/5.0 (X11; Linux x86_64; rv:157.0) Gecko/20100101 Firefox/157.0").unwrap());
    headers.insert("Accept", HeaderValue::from_str("*/*").unwrap());
    headers.insert("Accept-Language", HeaderValue::from_str("en-US,en;q=0.9").unwrap());

    if let Some(fp) = headers_file_path {
        if let Ok(contents) = std::fs::read_to_string(fp.as_str()) {
            for line in contents.lines() {
                if let Some((name, value)) = line.split_once(':') {
                    headers.insert(
                        HeaderName::from_bytes(name.trim().as_bytes()).unwrap(),
                        HeaderValue::from_str(value.trim()).unwrap(),
                    );
                }
            }
        } else {
            println!("Warning: Can't open file: \"{fp}\"");
        }
    }

    // setup
    let client = Arc::new(Client::builder()
        .default_headers(headers)
        .build()?
    );
    let tmp_dir_path = create_tmp_dir()?;

    // playlist
    println!("> Downloading and parsing M3U8 ...");

    let res = client.get(url.as_str())
        .send().await?
        .bytes().await?;
    
    let playlist = m3u8_rs::parse_playlist_res(&res)?;
    let playlist = match playlist {
        Playlist::MediaPlaylist (p) => p,
        Playlist::MasterPlaylist(p) => {
            for (i, variant) in p.variants.iter().enumerate() {
                let var_url = url.join(&variant.uri)?;

                print!("{}. {} ",
                    i + 1,
                    var_url.path_segments().and_then(|x| x.last()).unwrap_or("-"),
                );
                if let Some(res) = variant.resolution {
                    print!("| {}x{} ", res.width, res.height);
                }
                println!("| {}/s", HumanBytes(variant.bandwidth));
            }

            let mut input = String::new();
            let mut selected = p.variants.len() - 1;
            loop {
                print!("Choose a variant to download (default={selected}): ");
                let _ = io::stdout().flush();
                io::stdin().read_line(&mut input)?;

                if input.trim().is_empty() {
                    break;
                }

                if let Ok(n) = input.trim().parse::<usize>() {
                    if n > p.variants.len() {
                        println!("Invalid!!!");
                        continue;
                    }

                    selected = n - 1;
                    break;
                }
            }

            // ---
            url = url.join(&p.variants.get(selected).unwrap().uri)?;
            
            let res = client.get(url.as_str())
                .send().await?
                .bytes().await?;

            // ---
            let playlist = m3u8_rs::parse_playlist_res(&res)?;

            match playlist {
                Playlist::MediaPlaylist (p) => p,
                Playlist::MasterPlaylist(_) => return Err(AppErr::User(String::from("Found master playlist inside master playlist")))
            }
        }
    };

    let media_seq = playlist.media_sequence;

    // encryption
    println!("> Preparing things ...");
    
    let key_cache = new_shared_key_cache();
    let mut keys  = Vec::<(usize, Option<([u8; 16], [u8; 16])>)>::new();

    for (i, seg) in playlist.segments.iter().enumerate() {
        if let Some(key) = &seg.key {
            match key.method {
                m3u8_rs::KeyMethod::None => {
                    keys.push((i, None));
                }
                m3u8_rs::KeyMethod::AES128 => {
                    let key_uri = key.uri.as_ref().ok_or(AppErr::Other(String::from("Missing key URI.")))?;
                    
                    let key_bytes = {
                        let mut cache = key_cache.lock().await;
                        cache.get(key_uri, &client).await?
                    };

                    let iv = match &key.iv {
                        Some(iv) => {
                            let hex = iv.strip_prefix("0x")
                                .ok_or(AppErr::Other(String::from("Invalid IV format.")))?;

                            if hex.is_empty() || hex.len() > 32 {
                                return Err(AppErr::Other(String::from("Invalid IV length.")));
                            }

                            let val = u128::from_str_radix(hex, 16)
                                .map_err(|_| AppErr::Other(String::from("Invalid IV.")))?;

                            val.to_be_bytes()
                        },
                        None => {  // logic: if iv not present, its the media sequence number
                            let media_seq_num = u64::try_from(media_seq as usize + i)
                                .map_err(|_| AppErr::Other(String::from("fu1")))?;
                            
                            let mut iv = [0u8; 16];
                            iv[8..].copy_from_slice(&media_seq_num.to_be_bytes());
                            iv
                        }
                    };

                    keys.push((i, Some((key_bytes, iv))));
                }
                _ => return Err(AppErr::Other(String::from("Unknown chunk encryption!")))
            }
        } else {
            keys.push((i, None));
        }
    }

    let keys = Arc::new(keys);

    // ---
    println!("> Starting download ..."); 
    
    let mut has_init_file = false;
    if let Some(first_seg) = playlist.segments.first() {
        if let Some(map) = &first_seg.map {  // logic: if first segment has map, it contains an init file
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

    let ext = if has_init_file { "m4s" } else { "ts" };
    
    let mut set = JoinSet::new();
    let sem = Arc::new(Semaphore::new(n_parallel_downloads));

    let n_segments = playlist.segments.len();
    let bar = ChunkBar::new(n_segments as u64);

    for (i, segment) in playlist.segments.into_iter().enumerate() {
        let client = Arc::clone(&client);
        let keys = Arc::clone(&keys);
        let sem = Arc::clone(&sem);
        let bar = bar.clone();

        let seg_url = url.join(&segment.uri)?;
        
        let seg_filename = format!("seg{i:04}.{ext}");
        let seg_path = tmp_dir_path.join(&seg_filename);
        
        set.spawn(async move {
            let _permit = sem.acquire().await.unwrap();

            let mut last_err: Option<AppErr> = None;

            for attempt in 0..max_tries {
                let res: AppRes<Vec<u8>> = async {
                    let res = client.get(seg_url.clone()).send().await?;

                    let status = res.status();
                    let data = res.bytes().await?.to_vec();

                    if !status.is_success() {
                        return Err(AppErr::Other(format!(
                            "Segment {i}: HTTP {status}, first bytes: {:?}",
                            &data[..data.len().min(64)]
                        )));
                    }
                    
                    let data = match get_nearest_value(&keys, i).flatten() {
                        Some((key, iv)) => decrypt_aes128_cbc(data, &key, &iv)?,
                        None => data
                    };

                    Ok(data)
                }.await;

                match res {
                    Ok(data) => {
                        let mut file = File::create(&seg_path)?;
                        file.write_all(&data)?;

                        bar.add_bytes(data.len() as u64);
                        bar.chunk_done();

                        return Ok::<_, AppErr>((i, seg_filename));
                    }
                    Err(e) => {
                        last_err = Some(e);

                        if attempt + 1 < MAX_TRIES {
                            time::sleep(retry_delay).await;
                        }
                    }
                }
            }

            Err(last_err.unwrap())
        });
    }
    
    let mut downloaded_files = Vec::new();

    while let Some(res) = set.join_next().await {
        downloaded_files.push(res??);
    }
    print!("\n");

    bar.pb.finish();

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
    for (_i, filename) in downloaded_files {
        let src_file = File::open(tmp_dir_path.join(filename))?;
        let mut reader = BufReader::new(src_file);

        io::copy(&mut reader, &mut writer)?;
    }

    writer.flush()?;

    // ---
    println!("> Starting remux ...");

    let out_file_path = out_file_path.unwrap_or(
        url.path_segments()
            .and_then(|segs| segs.filter(|seg| !seg.is_empty()).last())
            .map_or(
                String::from(OUTPUT_FILENAME),
                |x| format!("{x}.mp4")
            )
    );

    if PathBuf::from(out_file_path.as_str()).exists() {
        println!("File with same name already exists. Removing it.");
        fs::remove_file(&out_file_path)?;
    }
    
    let mut cmd = Command::new("ffmpeg");
    cmd.stdout(Stdio::null()).stderr(Stdio::null())
       .arg("-i").arg(concat_file_path)
       .arg("-c").arg("copy");
    if has_init_file {
        cmd.arg("-movflags").arg("+faststart");
    }
    cmd.arg(out_file_path);
    
    println!("Running command: {:?}", cmd);

    let stat = cmd.status()?;
    if !stat.success() {
        return Err(AppErr::Other(String::from("FFmpeg failed.")));
    }
    
    // exit
    println!("> Cleaning ...");

    fs::remove_dir_all(&tmp_dir_path)?;
    
    Ok(())
}

// --- main
const N_PARALLEL_DOWNLOADS: usize = 8;
const MAX_TRIES: usize = 3;
const RETRY_DELAY: u64 = 2;  // seconds

#[derive(Parser, Debug)]
#[command(about = "Parallel HLS downloader")]
struct Args {
    url: String,

    #[arg(short = 'n', default_value_t = N_PARALLEL_DOWNLOADS)]
    n_parallel_downloads: usize,
    
    #[arg(short = 'o', long)]
    out: Option<String>,
    
    #[arg(short = 'd', long)]
    headers: Option<String>,
    
    #[arg(short = 't', long, default_value_t = MAX_TRIES)]
    max_tries: usize,

    #[arg(short = 'r', long, default_value_t = RETRY_DELAY)]
    retry_delay: u64,
}

#[tokio::main]
async fn main() {
    let args = Args::parse();

    if let Err(err) = download_hls_vid(
        args.url.as_str(),
        args.n_parallel_downloads,
        args.out,
        args.headers,
        args.max_tries,
        Duration::from_secs(args.retry_delay)
    ).await {
        println!("Error: {}", err);
    } else {
        println!("> DONE!");
    }
}