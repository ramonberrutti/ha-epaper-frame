//! MQTT topics used by both programs.

/// The picture to draw. Retained, app to frame.
pub const PICTURE: &str = "photo_frame/frame/picture";
/// What the frame is doing, as a [`crate::status::Status`]. Retained, frame to app.
pub const FRAME_STATUS: &str = "photo_frame/frame/status";
/// `online` or `offline`. Retained, set by the frame and its last will.
pub const FRAME_ONLINE: &str = "photo_frame/frame/online";

pub const ONLINE: &str = "online";
pub const OFFLINE: &str = "offline";

/// Room for one picture and its topic. MQTT libraries often stop at 10 KB.
pub const MAX_PACKET_BYTES: usize = crate::MESSAGE_BYTES + 1024;
