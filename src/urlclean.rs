const HOSTS: [&str; 5] = [
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanUrl {
    pub video: Option<String>,
    pub list: Option<String>,
}

impl CleanUrl {
    pub fn is_both(&self) -> bool {
        self.video.is_some() && self.list.is_some()
    }

    pub fn just_video(&self) -> Option<CleanUrl> {
        self.video.as_ref().map(|video| CleanUrl {
            video: Some(video.clone()),
            list: None,
        })
    }

    pub fn just_list(&self) -> Option<CleanUrl> {
        self.list.as_ref().map(|list| CleanUrl {
            video: None,
            list: Some(list.clone()),
        })
    }

    pub fn to_url(&self) -> String {
        match (&self.video, &self.list) {
            (Some(video), Some(list)) => {
                format!("https://www.youtube.com/watch?v={video}&list={list}")
            }
            (Some(video), None) => format!("https://www.youtube.com/watch?v={video}"),
            (None, Some(list)) => format!("https://www.youtube.com/playlist?list={list}"),
            (None, None) => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    Empty,
    Invalid,
    NotYouTube,
    NoContent,
}

impl UrlError {
    pub fn message(&self) -> &'static str {
        match self {
            UrlError::Empty => "Please enter a YouTube URL.",
            UrlError::Invalid => "This URL is not valid.",
            UrlError::NotYouTube => "This is not a YouTube URL.",
            UrlError::NoContent => "This URL does not point to a YouTube video or playlist.",
        }
    }
}

fn valid_id(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

pub fn clean_url(input: &str) -> Result<CleanUrl, UrlError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(UrlError::Empty);
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(UrlError::Invalid);
    }

    let rest = match trimmed.find("://") {
        Some(position) => {
            let scheme = &trimmed[..position];
            if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
                return Err(UrlError::Invalid);
            }
            &trimmed[position + 3..]
        }
        None => trimmed,
    };

    let rest = rest.split('#').next().unwrap_or("");

    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let after = &rest[authority_end..];

    if authority.is_empty() || authority.contains('@') {
        return Err(UrlError::Invalid);
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|character| character.is_ascii_digit()) => host,
        Some(_) => return Err(UrlError::Invalid),
        None => authority,
    };
    let host = host.to_ascii_lowercase();
    if !HOSTS.contains(&host.as_str()) {
        return Err(UrlError::NotYouTube);
    }

    let (path, query) = match after.split_once('?') {
        Some((path, query)) => (path, query),
        None => (after, ""),
    };

    let mut video: Option<String> = None;
    let mut list: Option<String> = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "v" if video.is_none() => video = Some(value.to_string()),
            "list" if list.is_none() => list = Some(value.to_string()),
            _ => {}
        }
    }

    let segments: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if host == "youtu.be" {
        if let Some(id) = segments.first() {
            video = Some((*id).to_string());
        }
    } else if segments.len() >= 2 && segments[0] == "shorts" {
        video = Some(segments[1].to_string());
    }

    let video = video.filter(|video| !video.is_empty());
    let mut list = list.filter(|list| !list.is_empty());

    if let Some(video) = &video {
        if !valid_id(video) {
            return Err(UrlError::Invalid);
        }
    }
    if let Some(list_id) = &list {
        if !valid_id(list_id) {
            return Err(UrlError::Invalid);
        }
        if list_id.starts_with("RD") {
            list = None;
        }
    }

    if video.is_none() && list.is_none() {
        return Err(UrlError::NoContent);
    }
    Ok(CleanUrl { video, list })
}
