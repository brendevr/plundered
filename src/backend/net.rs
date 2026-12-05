use std::io::Read;
use std::time::Duration;

const STALL_TIMEOUT: Duration = Duration::from_secs(30);

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(STALL_TIMEOUT))
        .timeout_per_read(Some(STALL_TIMEOUT))
        .timeout_per_write(Some(STALL_TIMEOUT))
        .user_agent("Plundered")
        .build()
        .new_agent()
}

const CONNECTIVITY_URLS: [&str; 3] = [
    "https://www.youtube.com/generate_204",
    "https://connectivitycheck.gstatic.com/generate_204",
    "https://cp.cloudflare.com/generate_204",
];
const CONNECTIVITY_TIMEOUT: Duration = Duration::from_secs(5);

pub fn is_online() -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(CONNECTIVITY_TIMEOUT))
        .http_status_as_error(false)
        .user_agent("Plundered")
        .build()
        .new_agent();
    let (sender, receiver) = std::sync::mpsc::channel();
    for url in CONNECTIVITY_URLS {
        let agent = agent.clone();
        let sender = sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(agent.head(url).call().is_ok());
        });
    }
    drop(sender);
    receiver.iter().any(|responded| responded)
}

pub fn get_string(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| format!("{url}: {error}"))?
        .body_mut()
        .read_to_string()
        .map_err(|error| format!("{url}: {error}"))
}

pub fn get_bytes(
    agent: &ureq::Agent,
    url: &str,
    mut progress: impl FnMut(u64),
) -> Result<Vec<u8>, String> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| format!("{url}: {error}"))?;
    let mut reader = response.body_mut().as_reader();
    let mut output = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|error| format!("{url}: {error}"))?;
        if count == 0 {
            break;
        }
        output.extend_from_slice(&buffer[..count]);
        progress(output.len() as u64);
    }
    Ok(output)
}
