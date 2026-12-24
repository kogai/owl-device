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
- `BOOK` を引数で渡さず、シェルに環境変数 `BOOK` があると、その値が本の識別名に使われる。Task が環境変数をテンプレートの変数として読むためと見込んでいるが、Task の文書と照らしていない（推測）。
- 本の識別名は、空でなく、`.` と `..` でなく、区切りを含まないものにする。`book-gen` がこれを確かめ、合わなければ何も書かずに止まる。
- `books/<本の識別名>/` の下に、本文の zip（`source.zip`）、zip を取った URL（`source.url`）、リクエストごとの合成のリクエストと応答（`responses/<リクエストの名前>.json`）、EPUB（`<本の識別名>.epub`）を置く。`books/` はコミットから外す。
- 本文の zip は `book-gen` が取る。取った本文が zip として読めなければ（HTML のエラーページなど）、保存せずに止まる。走らせ直すと取り直す。
- `source.url` と同じ URL を渡すと、保存した `source.zip` が読めるときだけ、取り直さずにそれを使う。読めなければ取り直して上書きする。同じ本の識別名で別の URL を渡すと、誤りで止まる。別の本は別の識別名で作る。
- 本文を章と文に分け、文ごとに `<mark>` を置いた SSML を、Google Cloud TTS の v1beta1 の `text:synthesize` に送る。応答の `timepoints` から文ごとの区間を SMIL にする。
- `responses/<リクエストの名前>.json` は、送ったリクエストの本体と応答を `{"request": …, "response": …}` の形で持つ。`request` と `response` の値は、送ったリクエストの本体と応答の本体を、それぞれ文字列で持つ。保存したリクエストの本体がいまのリクエストと違えば、そのリクエストだけ頼み直す。
- 文ごとの `<mark>` とリクエストの終わりの `<mark>` の時刻が欠けている応答と、時刻が本文の順に前へ戻る応答と、合成の結果の全体の長さが 0 の応答は、保存せずに誤りで止まる。走らせ直すと、そのリクエストを頼み直す。
- 合成に失敗すると、そこで止まる。それまでの応答は保存されているので、同じ引数で走らせ直すと、応答のないリクエストだけを送って続ける。
- 声は言語（`ja-JP`）だけを指定し、声の名前を省く。そのとき Google が言語から既定の声を選んで読むと見込んでいる。声の指定は [`VoiceSelectionParams` のリファレンス](https://cloud.google.com/text-to-speech/docs/reference/rest/v1beta1/VoiceSelectionParams) にあるが、この見込みはリファレンスと照らしていない（推測）。

## API キー

API キーは `infra/` の Terraform で作り、Claude Code のクラウドのセッションの環境のネットワークシークレットに登録する。作り方と登録の手順は [`infra/README.md`](infra/README.md) にある。プロキシが `texttospeech.googleapis.com` へのリクエストに `x-goog-api-key` のヘッダを差し込む予定である。

プログラムはキーを持たない。環境変数 `GOOGLE_TTS_API_KEY` があればその値を `x-goog-api-key` で送り、なければダミーの値を送る。プロキシが、送ったダミーの値を本物に差し替えるかは、確かめていない。キーをファイル・コミット・ログに書かない。
