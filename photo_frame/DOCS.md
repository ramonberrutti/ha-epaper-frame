# Photo frame

## Before you start

1. Install and start the Mosquitto broker app.
2. Create a folder called `frame` in **Media** and upload photos to it (JPEG, PNG
   or WebP).
3. Photos in subfolders, such as `frame/special`, only appear when you ask for them.

The frame appears by itself as a device called **Photo frame** under the MQTT
integration.

## Change the photo on a schedule

```yaml
alias: "Photo frame: daily photos"
triggers:
  - trigger: time
    at: ["09:00:00", "18:00:00"]
actions:
  - action: button.press
    target:
      entity_id: button.photo_frame_next_photo
```

## Show a particular photo

It stays until the next change.

```yaml
alias: "Photo frame: rain"
triggers:
  - trigger: state
    entity_id: weather.home
    to: rainy
actions:
  - action: text.set_value
    target:
      entity_id: text.photo_frame_show_photo
    data:
      value: special/rain.jpg
```

A refresh takes 20 to 35 seconds and flashes the screen.

## Settings

- **family_name**: the name of the family photos in the Source list.
- **rotate_180**: turn on if the frame is mounted upside down.
