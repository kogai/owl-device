provider "google" {
  project = var.project_id
  # API Keys API を利用者の認証情報で呼ぶと割り当てのプロジェクトを求められると見込んで、そのプロジェクトを割り当ての対象にする。試していない。
  user_project_override = true
  billing_project       = var.project_id
}

resource "google_project_service" "texttospeech" {
  service = "texttospeech.googleapis.com"
  # 既存のプロジェクトでほかの用途が使っているかもしれないので、destroy で無効にしない。
  disable_on_destroy = false
}

resource "google_project_service" "apikeys" {
  service            = "apikeys.googleapis.com"
  disable_on_destroy = false
}

resource "google_apikeys_key" "texttospeech" {
  name         = "owl-device-texttospeech-${var.key_generation}"
  display_name = "owl-device Text-to-Speech"

  restrictions {
    api_targets {
      service = google_project_service.texttospeech.service
    }
  }

  depends_on = [google_project_service.apikeys]

  lifecycle {
    create_before_destroy = true
  }
}
