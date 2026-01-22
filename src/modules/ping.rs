pub fn handle(msg: &str) -> Option<String> {
    if msg == ".ping" {
        Some("pong".to_owned())
    } else {
        None
    }
}
