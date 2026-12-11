terraform {
  required_version = ">= 1.11"

  required_providers {
    subako = {
      source  = "subako-ai/subako"
      version = "~> 0.2.11"
    }
  }
}

# Uses the Subako CLI's credential and the workspace `subako workspace use`
# selected. Set SUBAKO_WORKSPACE (or workspace_id here) to pin another one, and
# SUBAKO_TOKEN to use an API key instead, as in CI.
provider "subako" {}

resource "subako_function" "emoji" {
  source_dir = "${path.module}/functions/emoji"
}

resource "subako_agent" "slack_emoji" {
  # 名前、モデルと指示
  name              = var.agent_name
  model_provider_id = "01a17bc6-1f73-7460-92fd-dc9b270f1e4e" # Subako (日本リージョン)
  system_prompt = trimspace(<<-EOT
    社内のSlackに登録するカスタム絵文字を作ります。送られた画像から、絵文字にしたときに一目で分かる部分を選び、背景を切り抜いて、128×128のPNGにします。make_emojiのプレビューで、Slackのライトテーマとダークテーマで小さく表示したときにも見分けられるか確かめてください。できあがったPNGは、必ずattachで添付して返してください。
  EOT
  )

  model = {
    openai_responses = {
      name           = "crow"
      max_tokens     = 8192
      context_window = 128000
    }
  }

  # Function
  functions = [{
    name           = "emoji"
    source         = { workspace = { function_id = subako_function.emoji.id } }
    default_policy = "allow"
    network        = { none = {} } # ネットワークなし
  }]

  # 添付ファイル
  attachments = "enabled"
}
