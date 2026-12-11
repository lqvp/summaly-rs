# summaly-rs

[misskey-dev/summaly](https://github.com/misskey-dev/summaly) 互換の軽量サマリープロキシです。Rust製の単一バイナリが通常のOpenGraph/Twitter Card/oEmbed抽出を行い、サイト別の詳細抽出はRust内蔵のサイト別モジュールで補強します。

mei23/summaly のプラグイン構成を参考にしつつ、サイト別モジュールは現行サイト/API向けに実装しています。

## 特徴

- `GET /?url=...&lang=...` と `GET /url?url=...&lang=...`
- 本家互換フィールド: `title`, `icon`, `description`, `thumbnail`, `thumbnailStyle`, `sitename`, `player`, `sensitive`, `activityPub`, `fediverseCreator`, `url`
- mei23派生互換の `medias`
- サイト別の詳細情報を `extra` に任意JSONで返却
- OpenGraph / Twitter Card / oEmbed / ActivityPub alternate / fediverse:creator の抽出
- iframe permissionの検証付きoEmbed player抽出
- リダイレクトごとのhttp/https・公開IP検証、検証済みアドレスへのDNSピン留め、レスポンスサイズ上限
- サイト別処理はRust製単一バイナリに内蔵。外部プロセスやPython runtimeは不要です

## 内蔵サイト別モジュール

| モジュール | 方式 | 主な追加情報 |
| --- | --- | --- |
| `x` | X/Twitter syndication API | 本文、画像一覧、作者、いいね/返信数、動画情報 |
| `wikipedia` | MediaWiki Action API | 要約、ページ画像、canonical URL |
| `amazon` | 商品ページの現行markup | 商品名、説明、高解像度画像、画像バリアント、ASIN |
| `youtube` | 公式oEmbed + watchページのplayer response | embed player、詳細description、再生数、動画長、keywords |
| `spotify` | 公式oEmbed | embed player、entity type/id、サムネイル寸法 |
| `soundcloud` | 公式oEmbed | embed player、作者、説明、サムネイル |
| `apple_music` | Apple Music oEmbed + 商品ページmetadata | embed player、作者、country/type/id、サムネイル |
| `tiktok` | 公式oEmbed + ページ内の現行state | embed player、本文、作者、音楽、統計、サムネイル |
| `nicovideo` | schema.org VideoObject JSON-LD | embed player、作者、再生数/コメント数、投稿日 |
| `vimeo` | 公式oEmbed | embed player、作者、動画長、説明、サムネイル |
| `pixiv` | 現行 `ajax` API | 作品種別、作者、tags、ページ画像一覧、統計、R-18判定 |
| `twitch` | ページmetadata + embed player生成 | channel/video/clip種別、サムネイル、設定時のembed player |
| `dlsite` | 商品ページ + schema.org Product JSON-LD | サークル、価格、評価、商品画像一覧、work/announce補正 |

XやYouTubeなどはサイト側の仕様変更で失敗することがあります。サイト別モジュールが失敗した場合は通常のHTML抽出へフォールバックします。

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

## Cloudflare Workers

同じスクレイピング実装をwasmへコンパイルし、Cloudflare Workersでも実行できます。`GET /` と `GET /url` は通常版と同じです。

```sh
rustup target add wasm32-unknown-unknown
npm ci
npm run worker:dev
```

デプロイ:

```sh
npx wrangler login
npm run worker:deploy
```

Workers版はCloudflare Cache APIでレスポンスをキャッシュします。キャッシュキーは `url` と有効な `lang` を正規化した値です。成功レスポンスはサイト別モジュールのTTL指定を優先し、なければ `SUMMALY_CACHE_TTL`（既定 604800秒）、エラーレスポンスは `SUMMALY_ERROR_CACHE_TTL`（既定 3600秒）です。`SUMMALY_CACHE=false` で無効化できます。Cache APIの内容はデータセンター内に限定され、グローバルへ即時複製されるわけではありません。

`wrangler.jsonc` の `vars` で `SUMMALY_USER_AGENT`、`SUMMALY_FOLLOW_REDIRECTS`、`SUMMALY_OPERATION_TIMEOUT`、`SUMMALY_CONTENT_LENGTH_LIMIT`、`SUMMALY_TWITCH_PLAYER_PARENT` などを上書きできます。Workersのfetchでは接続先IPへピン留めできないため、DNS解決結果まで検証する通常版のSSRF対策とは完全には一致しません。スキームとIPリテラルは検証し、`SUMMALY_ALLOW_PRIVATE_NETWORKS` はWorkers版では有効にしません。WorkersのURLは公開エンドポイントになるため、必要に応じてCloudflare Access・WAF・Rate Limitingで保護してください。

## Docker

ghcr.io公開イメージを使えます。`latest` は `master` 追従、tag付きReleaseでは `v0.1.0` / `0.1.0` / `0.1` も公開されます。

```sh
docker pull ghcr.io/lqvp/summaly-rs:latest
docker run --rm -p 127.0.0.1:3000:3000 ghcr.io/lqvp/summaly-rs:latest
```

ローカルbuild:

```sh
docker build -t summaly-rs .
docker run --rm -p 127.0.0.1:3000:3000 summaly-rs
```

Compose例:

```yaml
services:
  summaly:
    image: ghcr.io/lqvp/summaly-rs:latest
    restart: unless-stopped
    ports:
      - 127.0.0.1:3000:3000
```

## Release

`v*` tagをpushすると、GitHub Releaseへstatic Linux x86_64 binaryが添付され、ghcr.ioへlinux/amd64 Docker imageが公開されます。

```sh
git tag v0.1.0
git push origin v0.1.0
```

### 初回のghcr公開

GitHub Packagesは初回publish時にpackageをprivateで作ります。最初のworkflowでanonymous access checkが失敗したら、GitHub Packagesの `summaly-rs` → **Package settings** → **Change visibility** で **Public** に変更し、workflowをrerunしてください。その後、認証情報のない環境で次が成功することを確認してください。

```sh
docker pull ghcr.io/lqvp/summaly-rs:latest
```

Release binaryの展開例:

```sh
tar -xzf summaly-rs-*-x86_64-unknown-linux-musl.tar.gz
./summaly-rs --config summaly.yml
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
| `SUMMALY_TWITCH_PLAYER_PARENT` | なし |
| `SUMMALY_CACHE` (Workers) | `true` |
| `SUMMALY_CACHE_TTL` (Workers) | `604800` seconds |
| `SUMMALY_ERROR_CACHE_TTL` (Workers) | `3600` seconds |

`allowPrivateNetworks` はローカルテスト専用です。公開サービスでは有効にしないでください。

Twitchのembed playerを有効にするには、Misskeyなど実際にiframeを埋め込む公開ホスト名を `twitchPlayerParent` / `SUMMALY_TWITCH_PLAYER_PARENT` に設定してください。Twitch側の仕様上、未設定では再生可能なplayer URLを発行できません。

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
```
