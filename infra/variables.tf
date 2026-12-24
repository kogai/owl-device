variable "project_id" {
  description = "API キーを作る既存の GCP プロジェクトの ID"
  type        = string
}

variable "key_generation" {
  description = "API キーの世代。値を上げて apply すると、キーを作り直す"
  type        = number
  default     = 1
}
