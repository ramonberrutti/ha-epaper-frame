//! The message that makes the frame appear in Home Assistant, and its topics.

use frame_core::topic::{FRAME_ONLINE, OFFLINE, ONLINE};
use serde_json::{Value, json};

pub const DISCOVERY: &str = "homeassistant/device/photo_frame/config";
/// Home Assistant says `online` here after a restart.
pub const HOME_ASSISTANT: &str = "homeassistant/status";
pub const APP_ONLINE: &str = "photo_frame/app/online";

pub const NEXT: &str = "photo_frame/set/next";
pub const SHOW: &str = "photo_frame/set/show";
pub const SOURCE: &str = "photo_frame/set/source";
pub const COLOUR: &str = "photo_frame/set/colour";

pub const IMAGE_STATE: &str = "photo_frame/state/image";
pub const SHOW_STATE: &str = "photo_frame/state/show";
pub const SOURCE_STATE: &str = "photo_frame/state/source";
pub const COLOUR_STATE: &str = "photo_frame/state/colour";
pub const STATUS_STATE: &str = "photo_frame/state/status";
pub const INFO_STATE: &str = "photo_frame/state/info";
pub const CHANGED_STATE: &str = "photo_frame/state/changed";

/// Everything the app listens to.
pub const SUBSCRIPTIONS: [&str; 6] = [
    NEXT,
    SHOW,
    SOURCE,
    COLOUR,
    HOME_ASSISTANT,
    frame_core::topic::FRAME_STATUS,
];

pub fn message(sources: &[&str]) -> Value {
    let availability = |topic| {
        json!({
            "topic": topic,
            "payload_available": ONLINE,
            "payload_not_available": OFFLINE,
        })
    };
    let state = "{{ value_json.state }}";
    json!({
        "device": {
            "identifiers": ["photo_frame"],
            "name": "Photo frame",
            "manufacturer": "Pimoroni",
            "model": "Inky Impression 7.3\"",
        },
        "origin": { "name": "frame-app", "sw_version": env!("CARGO_PKG_VERSION") },
        // Usable only while both the frame and this app are running.
        "availability": [availability(FRAME_ONLINE), availability(APP_ONLINE)],
        "availability_mode": "all",
        "components": {
            "image": {
                "platform": "image",
                "unique_id": "photo_frame_image",
                "name": "Current photo",
                "image_topic": IMAGE_STATE,
                "content_type": "image/jpeg",
            },
            "next": {
                "platform": "button",
                "unique_id": "photo_frame_next",
                "name": "Next photo",
                "icon": "mdi:skip-next",
                "command_topic": NEXT,
            },
            "show": {
                "platform": "text",
                "unique_id": "photo_frame_show",
                "name": "Show photo",
                "icon": "mdi:image-search",
                "command_topic": SHOW,
                "state_topic": SHOW_STATE,
                "min": 0,
                "max": 255,
            },
            "source": {
                "platform": "select",
                "unique_id": "photo_frame_source",
                "name": "Source",
                "icon": "mdi:image-multiple",
                "command_topic": SOURCE,
                "state_topic": SOURCE_STATE,
                "options": sources,
            },
            "colour": {
                "platform": "number",
                "unique_id": "photo_frame_colour",
                "name": "Colour strength",
                "icon": "mdi:palette",
                "entity_category": "config",
                "command_topic": COLOUR,
                "state_topic": COLOUR_STATE,
                "min": 0,
                "max": 100,
                "step": 5,
                "mode": "slider",
                "unit_of_measurement": "%",
            },
            "status": {
                "platform": "sensor",
                "unique_id": "photo_frame_status",
                "name": "Status",
                "icon": "mdi:image-frame",
                "device_class": "enum",
                "options": ["Ready", "Updating", "Problem"],
                "state_topic": STATUS_STATE,
                "value_template": state,
                "json_attributes_topic": STATUS_STATE,
                "json_attributes_template": "{{ {'detail': value_json.detail} | tojson }}",
            },
            "info": {
                "platform": "sensor",
                "unique_id": "photo_frame_info",
                "name": "Photo info",
                "icon": "mdi:information-outline",
                "state_topic": INFO_STATE,
                "value_template": "{{ value_json.title }}",
                "json_attributes_topic": INFO_STATE,
            },
            "changed": {
                "platform": "sensor",
                "unique_id": "photo_frame_changed",
                "name": "Last changed",
                "device_class": "timestamp",
                "state_topic": CHANGED_STATE,
            },
        },
    })
}
