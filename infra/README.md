# infra

書籍を読み上げる仕組みが呼ぶ Google Cloud Text-to-Speech（`texttospeech.googleapis.com`）の API キーを、既存の GCP プロジェクトに Terraform で作る。

作るもの：

- Text-to-Speech API と API Keys API の有効化（`google_project_service`）。destroy しても API は無効にしない。
- `texttospeech.googleapis.com` だけを呼べる API キー（`google_apikeys_key`）。output `texttospeech_api_key` に sensitive として出す。

terraform と go-task の版はリポジトリのルートの `mise.toml` で、チェックサムはルートの `mise.lock` で固定する。task はルートの `Taskfile.yml` に置き、`infra/` で terraform を走らせる。google provider の版は `infra/.terraform.lock.hcl` で固定する。

## state

state はこのディレクトリの `terraform.tfstate` に置く（Terraform の既定の local backend）。state には API キーが平文で入るので、`.gitignore` でコミットから外している。state のファイルを人に渡したり、共有の場所に置いたりしない。キーを作り直すときは、変数 `key_generation`（既定は 1）の値を上げて `task infra:apply` を走らせる。apply のあとで新しいキーを登録し直す。`create_before_destroy` を付けたが、作り直しの動作は試していない。古いキーは同じ apply の中で消えると見込んでおり、その場合は登録し直すまで古いキーを付けた要求が失敗する（推測）。

## 前提

- 既存の GCP プロジェクトで、API の有効化と API キーの作成ができる権限（オーナーなど）を持つアカウント。
- `gcloud auth application-default login` で作った認証情報。provider は `user_project_override` で割り当ての対象をそのプロジェクトにする。これが要るかは試していない。
- Service Usage API（`serviceusage.googleapis.com`）がそのプロジェクトで有効なこと。

## 手順

クラウド環境の中ではなく、オーナーの手元の端末の、リポジトリのルートで走らせる。state とキーを、環境のファイルとセッションの出力に残さないためである。

1. `mise install` で terraform と go-task を入れる。
2. `export TF_VAR_project_id=<プロジェクトの ID>` でプロジェクトを渡す。
3. `task infra:check` で書式と設定を確かめる。
4. `task infra:apply` で計画を確かめて作る。
5. `task infra:key` でキーを表示する。キーはファイルやログに残さない。

Terraform でこの登録を扱えるかは調べていない。ここからは手で行う。

6. Claude Code のクラウド環境の設定で、ネットワークシークレットを登録する。宛先は `texttospeech.googleapis.com`、ヘッダは `x-goog-api-key`、値は手順 5 で表示したキーにする。
7. 端末の画面とクリップボードからキーを消す。

手順 6 の画面の操作は試しておらず、「クラウド環境の設定」「ネットワークシークレット」という画面の名前も確かめていない。
