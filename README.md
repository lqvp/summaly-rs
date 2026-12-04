# summaly-rs

[misskey-dev/summaly](https://github.com/misskey-dev/summaly) 互換の軽量サマリープロキシです。Rust製の単一バイナリが通常のOpenGraph/Twitter Card/oEmbed抽出を行い、サイト別の詳細抽出は外部プロセス型プラグインへ委譲します。

mei23/summaly のプラグイン構成を参考にしつつ、同梱プラグインは現行サイト/API向けに書き直しています。

## 特徴

- `GET /?url=...&lang=...` と `GET /url?url=...&lang=...`
- 本家互換フィールド: `title`, `icon`, `description`, `thumbnail`, `thumbnailStyle`, `sitename`, `player`, `sensitive`, `activityPub`, `fediverseCreator`, `url`
- mei23派生互換の `medias`
- サイト別の詳細情報を `extra` に任意JSONで返却
- OpenGraph / Twitter Card / oEmbed / ActivityPub alternate / fediverse:creator の抽出
- iframe permissionの検証付きoEmbed player抽出
- リダイレクトごとのhttp/https・公開IP検証、検証済みアドレスへのDNSピン留め、レスポンスサイズ上限
- 外部プロセス型プラグイン。プラグインはPython/Rust/Go/Nodeなど任意言語で書けます

## 同梱プラグイン

| プラグイン | 方式 | 主な追加情報 |
| --- | --- | --- |
| `x` | X/Twitter syndication API | 本文、画像一覧、作者、いいね/返信数、動画情報 |
| `wikipedia` | MediaWiki Action API | 要約、ページ画像、canonical URL |
| `amazon` | 商品ページの現行markup | 商品名、説明、高解像度画像、画像バリアント、ASIN |
| `youtube` | 公式oEmbed + watchページのplayer response | embed player、詳細description、再生数、動画長、keywords |
| `spotify` | 公式oEmbed | embed player、entity type/id、サムネイル寸法 |
| `iwara` | 現行 `api.iwara.tv` | 本文、サムネイル、作者、rating、tags、再生数など |
| `dlsite` | 商品ページ + schema.org Product JSON-LD | サークル、価格、評価、商品画像一覧、work/announce補正 |
| `nijie` | schema.org ImageObject JSON-LD | 画像URL、作者、寸法、投稿日時、sensitive |
| `komiflo` | 現行 `api.komiflo.com` | 表紙、ページ情報、likes、sensitive |

XやIwaraなどはサイト側の仕様変更で失敗することがあります。preプラグインが失敗した場合は通常のHTML抽出へフォールバックします。

## 実行

```sh
cp summaly.example.yml summaly.yml
cargo run --release -- --config summaly.yml
```

リクエスト:

```sh
curl 'http://127.0.0.1:3000/?url=https%3A%2F%2Fexample.com%2F&lang=ja-JP'
```

Misskey系の `summalyProxy` には通常 `http://127.0.0.1:3000/` を指定します。

## Docker

```sh
docker build -t summaly-rs .
docker run --rm -p 127.0.0.1:3000:3000 summaly-rs
```

Compose例:

```yaml
services:
  summaly:
    build: .
    restart: unless-stopped
    ports:
      - 127.0.0.1:3000:3000
```

## 設定

`summaly.example.yml` を参照してください。環境変数でも主要設定を上書きできます。

| 環境変数 | 既定値 |
| --- | --- |
| `SUMMALY_CONFIG` | なし |
| `SUMMALY_HOST` | `127.0.0.1` |
| `SUMMALY_PORT` | `3000` |
| `SUMMALY_USER_AGENT` | `SummalyBot/<version> (...)` |
| `SUMMALY_FOLLOW_REDIRECTS` | `false` |
| `SUMMALY_RESPONSE_TIMEOUT` | `20000` ms |
| `SUMMALY_OPERATION_TIMEOUT` | `60000` ms |
| `SUMMALY_CONTENT_LENGTH_LIMIT` | `10485760` bytes |
| `SUMMALY_CONTENT_LENGTH_REQUIRED` | `false` |
| `SUMMALY_ALLOW_PRIVATE_NETWORKS` | `false` |

`allowPrivateNetworks` はローカルテスト専用です。公開サービスでは有効にしないでください。

## プラグイン設定

```yaml
plugins:
  - name: x
    command: ./plugins/x.py
    hosts:
      - x.com
      - twitter.com
    phase: pre
    timeoutMs: 10000
```

- `command`: 実行ファイル。相対パスは設定ファイルの位置基準で解決されます
- `hosts`: 完全一致またはサブドメイン一致。先頭 `www.` は正規化されます
- `pathPattern`: 必要ならURL pathに適用する正規表現
- `phase`: `pre`, `post`, `both`
  - `pre`: 通常抽出の前に実行。成功すればその結果を返します
  - `post`: 通常抽出後に実行。返されたフィールドだけをマージします
  - `both`: 両方で候補にします
- `timeoutMs`: プラグインの実行制限時間

## プラグインプロトコル

プラグインはstdinでJSONを受け取り、stdoutへJSONを1回返します。stderrと非ゼロ終了は失敗として扱われ、coreは安全側へフォールバックします。

入力:

```json
{
  "url": "https://example.com/post/1",
  "lang": "ja-JP",
  "phase": "post",
  "summary": {
    "title": "既存の抽出結果",
    "player": {"url": null, "width": null, "height": null, "allow": []},
    "sensitive": false,
    "url": "https://example.com/post/1"
  }
}
```

`pre` では `summary` がありません。`post` では変更したいキーだけ返せます。`extra` オブジェクトは再帰的にマージされます。

出力例:

```json
{
  "thumbnail": "https://example.com/image.jpg",
  "sensitive": true,
  "medias": ["https://example.com/image.jpg"],
  "extra": {
    "author": {"name": "example"},
    "stats": {"likes": 10}
  }
}
```

URL系フィールドはhttp/https以外が除去されます。HTML/APIの取得はプラグイン側で行ってください。プラグインがクラッシュしてもcoreプロセスには影響しません。

## レスポンス例

```json
{
  "title": "jack on X",
  "icon": "https://abs.twimg.com/favicons/twitter.3.ico",
  "description": "just setting up my twttr",
  "thumbnail": "https://pbs.twimg.com/profile_images/...jpg",
  "thumbnailStyle": "summary_large_image",
  "sitename": "X",
  "player": {"url": null, "width": null, "height": null, "allow": []},
  "sensitive": false,
  "activityPub": null,
  "fediverseCreator": null,
  "url": "https://x.com/jack/status/20",
  "extra": {
    "author": {"name": "jack", "username": "jack"},
    "stats": {"likes": 325676, "replies": 19262}
  }
}
```

## 開発

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
python3 -m py_compile plugins/*.py
```
