# Subako Terraform Example: Slack Emoji Agent

A [Subako](https://subako.ai) agent that turns a photo or a logo you attach into a Slack custom emoji and attaches the PNG to its reply, defined with the [Subako Terraform Provider](https://github.com/subako-ai/terraform-provider-subako).

- Walkthrough (Japanese): [Subakoの添付ファイルで作る、Slack絵文字生成エージェント](https://zenn.dev/kikuvi/articles/subako-attachments-slack-emoji-agent)

## What's inside

| Resource | What it is |
| --- | --- |
| `subako_function.emoji` | A Function that removes backgrounds and fits the subject in a 128 × 128 PNG, previewed on Slack's light and dark themes ([source](emoji-function/)) |
| `subako_agent.slack_emoji` | Crow + the Function above, with attachments on |

The agent reads the image you attach, copies it to the Session Volume with `copy_to_volume`, cuts it out and fits it with the Function, looks at the preview, and hands the emoji back with `attach`.

## Requirements

- Terraform 1.11 or later
- [Subako CLI](https://github.com/subako-ai/subako-cli)
- To build the Function yourself: Rust with the `wasm32-wasip1` target (`emoji-function/rust-toolchain.toml` installs it)

## Usage

`functions/emoji/` holds the built `emoji` package, so you can deploy without building it. Its source is in [`emoji-function/`](emoji-function/), written in Rust with [subako-function-sdk](https://crates.io/crates/subako-function-sdk); to change the Function, edit it, run `emoji-function/package.sh`, and apply again.

```sh
# 1. Sign in to Subako and pick the Workspace to deploy to
subako login --org <organization handle> --server https://api.jp.cloud.subako.ai
subako workspace use <workspace name>

# 2. Deploy
terraform init
terraform apply
```

When the apply finishes, the Agent "Slack絵文字メーカー" is published in the Workspace. Start a new Session in the console with it, attach a photo with "ファイルを添付", and ask, for example:

```
この猫の写真をSlackの絵文字にしてください
```

The agent replies with `neko-slack-emoji.png` attached. Download it and add it in Slack under "Add emoji".

### Choosing the Workspace

The provider uses the Subako CLI's credentials and the Workspace selected with `subako workspace use`. To deploy to another Workspace without changing the CLI's selection, set `SUBAKO_WORKSPACE`:

```sh
SUBAKO_WORKSPACE=<workspace ID> terraform apply
```

In CI, pass an API key in `SUBAKO_TOKEN` instead of signing in with the CLI. An API key belongs to its own Workspace.

### Using the US region

`model_provider_id` in `main.tf` is the ID of the "Subako" Model Provider in the Japan region. To use the US region, leave out `--server` in `subako login` (the US region is the default), then look up the ID with "Copy Model Provider ID" in the menu on the console's Model Providers page, or with `subako model-provider list`, and replace it.

### Renaming the Agent

```sh
terraform apply -var 'agent_name=Slack Emoji (Terraform)'
```

## Cleaning up

```sh
terraform destroy
```

This deletes the Agent and its versions, and the Function. Deleting the Agent also deletes its Sessions.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

### Third-party components

`functions/emoji/assets/u2netp.onnx` is the small [U²-Net](https://github.com/xuebinqin/U-2-Net) model, as [rembg](https://github.com/danielgatis/rembg) converted it to ONNX, under the Apache License 2.0.
