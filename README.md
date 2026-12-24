# owl-device

DRM フリーの本（まずは青空文庫の作品）から、Google Cloud TTS で読み上げを合成し、文ごとの時刻を SMIL（EPUB 3 の Media Overlays）にした EPUB 3 を作る。

## 用意

ツールの版は `mise.toml` で固定する。

```sh
mise install
```

## テスト

```sh
mise exec -- task test
```

整形と lint を検査し、テストを走らせる。合成のテストは、Google Cloud TTS をまねた 127.0.0.1 の偽のサーバーに頼み、実際の API は呼ばない。

## 本を作る

```sh
mise exec -- task book SOURCE_URL=<青空文庫の本文の zip の URL> [BOOK=<本の識別名>]
```

- `BOOK` を渡さなければ、zip のファイル名から `.zip` を除いたものを本の識別名にする。
- `books/<本の識別名>/` の下に、本文の zip（`source.zip`）、リクエストごとの合成の応答（`responses/<リクエストの名前>.json`）、EPUB（`<本の識別名>.epub`）を置く。`books/` はコミットから外す。
- 本文を章と文に分け、文ごとに `<mark>` を置いた SSML を、Google Cloud TTS の v1beta1 の `text:synthesize` に送る。応答の `timepoints` から文ごとの区間を SMIL にする。
- 合成に失敗すると、そこで止まる。それまでの応答は保存されているので、同じ引数で走らせ直すと、応答のないリクエストだけを送って続ける。
- 声は言語（`ja-JP`）だけを指定し、Google が選ぶ既定の声で読む。

## API キー

API キーは Terraform（別に入る `infra/` の資源）で作り、この環境のネットワークシークレットに登録する。プロキシが `texttospeech.googleapis.com` へのリクエストに `x-goog-api-key` のヘッダを差し込む予定である。

プログラムはキーを持たない。環境変数 `GOOGLE_TTS_API_KEY` があればその値を `x-goog-api-key` で送り、なければダミーの値を送る。プロキシが、送ったダミーの値を本物に差し替えるかは、確かめていない。キーをファイル・コミット・ログに書かない。
