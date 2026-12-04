use std::io::Read;
use std::time::Duration;

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent("Plundered")
        .build()
        .new_agent()
}

pub fn is_online() -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        .user_agent("Plundered")
        .build()
        .new_agent();
    agent
        .head("https://www.youtube.com/generate_204")
        .call()
        .is_ok()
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
