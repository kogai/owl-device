output "texttospeech_api_key" {
  description = "texttospeech.googleapis.com だけに制限した API キー"
  value       = google_apikeys_key.texttospeech.key_string
  sensitive   = true
}
