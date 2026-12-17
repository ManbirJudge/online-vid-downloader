use std::fmt;

#[derive(Debug)]
pub(crate) enum ParseErr {
    M3U8(String),
    Url(url::ParseError)
}

#[derive(Debug)]
pub(crate) enum AppErr {
    Io {
        msg: Option<String>,
        err: std::io::Error
    },
    Net {
        msg: Option<String>,
        err: reqwest::Error
    },
    Parse {
        msg: Option<String>,
        err: ParseErr 
    },
    User(String),
    Other(String)
}

impl From<std::io::Error> for AppErr {
    fn from(err: std::io::Error) -> Self {
        Self::Io {
            msg: None,
            err
        }
    }
}

impl From<reqwest::Error> for AppErr {
    fn from(err: reqwest::Error) -> Self {
        Self::Net {
            msg: None,
            err
        }
    }
}

impl<'a> From<nom::Err<nom::error::Error<&'a [u8]>>> for AppErr {
    fn from(err: nom::Err<nom::error::Error<&'a [u8]>>) -> Self {
        Self::Parse {
            msg: None,
            err: ParseErr::M3U8(match err {
                nom::Err::Error(e) | nom::Err::Failure(e) => {
                    let ctxt = String::from_utf8_lossy(e.input);
                    let snippet = ctxt.chars().take(20).collect::<String>();
                    format!("Code: {:?}\n{}", e.code, snippet)
                }
                nom::Err::Incomplete(n) => format!("Need more data: {:?}", n)
            })
        }
    }
}

impl From<url::ParseError> for AppErr {
    fn from(err: url::ParseError) -> Self {
        Self::Parse {
            msg: None,
            err: ParseErr::Url(err)
        }
    }
}

impl From<tokio::task::JoinError> for AppErr {
    fn from(_err: tokio::task::JoinError) -> Self {
        Self::Other(String::from("Failed to join Tokio tasks."))
    }
}

impl fmt::Display for ParseErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseErr::M3U8(s) => write!(f, "M3U8 parsing error: {s}"),
            ParseErr::Url(e) => write!(f, "URL parse error: {e}"),
        }
    }
}

impl fmt::Display for AppErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppErr::Io { msg, err } => {
                let prefix = msg.as_deref().unwrap_or("IO error");
                write!(f, "{prefix}: {err}")
            }
            AppErr::Net { msg, err } => {
                let prefix = msg.as_deref().unwrap_or("Network error");
                write!(f, "{prefix}: {err}")
            }
            AppErr::Parse { msg, err } => {
                let prefix = msg.as_deref().unwrap_or("Parse error");
                write!(f, "{prefix}: {err}")
            }
            AppErr::User(s) => write!(f, "User error: {s}"),
            AppErr::Other(s) => write!(f, "Error: {s}"),
        }
    }
}

pub(crate) type AppRes<T> = std::result::Result<T, AppErr>;
