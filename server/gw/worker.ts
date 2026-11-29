// 공개 프런트(게이트웨이) — 오너 09-22 프런트/백엔드 분리 표준(~/.claude/rules/cloudflare-front-back-split.md).
// 데이터 바인딩·외부 키 없음. 웹 금고(../public/web-vault)는 Worker 를 거치지 않고 나가고, /api·/identity·/notifications·/icons 만 쿠키를 지우고(서버는 쿠키를 쓰지 않는다 — 토큰은 Authorization)
// 내부 키 헤더를 붙여 서비스 바인딩(BACKEND = 비공개 azet-pass)으로 그대로 넘긴다. 백엔드가 정한 헤더는 덮지 않고 HSTS·nosniff 만 채운다. 알림 웹소켓(101)은 그대로 돌려준다.
// The team page (AI agent access log and access settings): one self-contained file, talks to /api only.
import TEAM from "./team.html";
// The picture KakaoTalk, SMS and mail show beside an invite link (1200x630).
import INVITE_OG from "./invite-og-2.jpg";

interface Env {
  BACKEND: Fetcher;
  INTERNAL_KEY: string; // 백엔드와 같은 값 — wrangler secret (볼트 AZET_PASS_INTERNAL_KEY)
}

// io.azet.pass signing certificate (vault AZET_PASS_ANDROID_KEYSTORE_B64, alias azet-pass)
const ASSET_LINKS = [{ relation: ["delegate_permission/common.handle_all_urls"], target: { namespace: "android_app", package_name: "io.azet.pass",
  sha256_cert_fingerprints: ["7C:14:57:6D:08:E3:C3:5B:D3:96:94:1E:50:51:24:E5:C1:4B:78:93:DF:1C:8F:D1:E6:DF:9D:9D:F2:8E:9F:2B"] } },
  // AZET Pass Lite on Google Play: Play signs it with its own key (first), our upload key signs local builds (second)
  { relation: ["delegate_permission/common.handle_all_urls"], target: { namespace: "android_app", package_name: "io.azet.pass.lite",
  sha256_cert_fingerprints: ["96:2D:7A:DE:F6:C9:D5:1D:C3:EE:7F:14:F7:7B:51:99:52:B3:D3:70:F8:01:9B:6F:A4:43:F6:10:C9:D6:29:45",
    "7C:14:57:6D:08:E3:C3:5B:D3:96:94:1E:50:51:24:E5:C1:4B:78:93:DF:1C:8F:D1:E6:DF:9D:9D:F2:8E:9F:2B"] } }];

// iOS universal links: family invites (/invite#…) and the sign-up mail link open AZET Pass for iPhone when installed.
const AASA = { applinks: { details: [{ appIDs: ["95P4H2RG24.io.azet.pass"], components: [{ "/": "/invite*" }, { "/": "/redirect-connector.html*" }] }] },
  webcredentials: { apps: ["95P4H2RG24.io.azet.pass"] } };

// Family invite landing page: the token stays in the #fragment (never sent to a server); the page hands it to the app.
const INVITE = `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>AZET Pass</title><meta property="og:type" content="website"><meta property="og:site_name" content="AZET Pass"><meta property="og:title" content="초대장이 도착했어요 · AZET Pass"><meta property="og:description" content="가족이 비밀번호를 공유했어요. 누르면 앱에서 바로 열리고, 앱이 없으면 여기서 바로 가입돼요."><meta property="og:image" content="https://pass.azet.io/invite-og-2.jpg"><meta property="og:image:width" content="1200"><meta property="og:image:height" content="630"><meta name="twitter:card" content="summary_large_image"><style>body{margin:0;font:17px/1.5 -apple-system,system-ui,sans-serif;background:#f2f4f6;color:#1e1f21}
main{max-width:420px;margin:0 auto;padding:48px 20px;text-align:center}h1{font-size:26px;line-height:1.35;margin:20px 0 8px}p{color:#757779;margin:0 0 24px}
a.b{display:block;margin:8px 0;padding:16px;border-radius:16px;background:#3182f6;color:#fff;text-decoration:none;font-weight:600}a[hidden]{display:none}
a.s{background:#fff;color:#36383a}.logo{display:block;width:76px;height:76px;margin:0 auto}</style></head>
<body><main><svg class="logo" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024"><g transform="translate(512 512) scale(1) translate(-512 -512)"><rect width="1024" height="1024" rx="230" fill="#0d0d0d"/><g transform="translate(512 536) scale(.82) translate(-512 -512)"><path d="M262 822 512 196 762 822" fill="none" stroke="#fff" stroke-width="104" stroke-miterlimit="10"/><circle cx="512" cy="612" r="66" fill="#2f6fe8"/><path d="M486 650h52l26 172h-104z" fill="#2f6fe8"/></g></g></svg><h1 id="t">Your family invited you</h1><p id="d">Open this page on your phone. Install AZET Pass, then tap Open in the app.</p>
<a class="b" id="open" href="#">Open in AZET Pass</a><a class="b s" id="get" href="https://apps.apple.com/app/id6823484052">Get AZET Pass for iPhone</a>
<a class="b s" id="and" href="https://play.google.com/store/apps/details?id=io.azet.pass.lite">Get AZET Pass for Android</a><a class="b s" id="web" href="/team">Join in the browser</a></main>
<script>var $=function(i){return document.getElementById(i)};if((navigator.language||'').indexOf('ko')==0){$('t').textContent='가족이 AZET Pass에 초대했어요';$('d').textContent='휴대폰에서 이 페이지를 여세요. AZET Pass를 설치한 뒤 「앱에서 열기」를 누르면 돼요.';$('open').textContent='앱에서 열기';$('get').textContent='iPhone용 AZET Pass 받기';$('and').textContent='Android용 AZET Pass 받기'}
var u=navigator.userAgent,ios=/iPhone|iPad|iPod/.test(u)||(/Macintosh/.test(u)&&navigator.maxTouchPoints>1),droid=/Android/.test(u);if(droid)$('get').hidden=true;if(ios)$('and').hidden=true;if($('get').dataset.off){$('get').hidden=true;if(ios){$('open').className='b s';$('web').className='b';$('open').before($('web'));$('d').textContent=(navigator.language||'').indexOf('ko')==0?'iPhone 앱은 곧 나와요. 지금은 브라우저에서 바로 참여할 수 있어요.':'The iPhone app is coming soon. You can join in the browser now.'}}
$('open').href='azetpass://invite'+location.hash;$('web').href='/team'+location.hash;if((navigator.language||'').indexOf('ko')==0)$('web').textContent='브라우저에서 참여';</script></body></html>`;

// Until the App Store lists the app its link answers 404: the page then leaves the iPhone button out and puts "Join in the browser" first.
const APP_ID = "6823484052";
async function invitePage(): Promise<string> {
  // the store page itself, not the lookup API (it refuses requests from a Worker)
  const listed = await fetch(`https://apps.apple.com/kr/app/id${APP_ID}`, { cf: { cacheTtlByStatus: { "200-299": 1800, "404": 1800, "500-599": 0 }, cacheEverything: true }, headers: { "user-agent": "Mozilla/5.0" } } as RequestInit)
    .then((r) => r.status !== 404).catch(() => true);
  return listed ? INVITE : INVITE.replace('id="get"', 'id="get" data-off="1"');
}

// 데스크톱 판별 공개 릴리스 꼬리표. 새 판을 낼 때 이 값만 바꿔 배포한다(clients/ship-desktop-mac.sh·ship-desktop-win.sh --publish 뒤).
// 비어 있으면 그 운영체제의 피드는 404 — 앱은 「업데이트 없음」으로 조용히 넘어간다.
// The update: each ship script, after publishing, puts its feed file on the fixed release `desktop-feed`, and the
// feed names the installer, whose version gives its release (v<version>-mac1 / -win1). Publishing is all it takes.
const FEED_RELEASE = "desktop-feed";
const DESKTOP_FALLBACK: { mac: string; win: string } = { mac: "v2026.10.4-mac1", win: "v2026.10.4-win1" };
export function desktopTag(file: string): string {
  // Linux: azet-pass-<version>-linux-x64.AppImage lives on the v<version>-linux release.
  const linux = /^azet-pass-(\d+\.\d+\.\d+)-linux-/.exec(file);
  if (linux) return `v${linux[1]}-linux`;
  const kind = /mac/.test(file) ? "mac" : "win", v = /(\d+\.\d+\.\d+)\.(zip|dmg|exe|blockmap)/.exec(file);
  return v ? `v${v[1]}-${kind}1` : DESKTOP_FALLBACK[kind];
}

// 우리가 직접 내주는 화면(/team·/invite): 어디에도 끼워 넣을 수 없고, 화면 안의 스크립트·같은 주소로의 요청만 허용한다.
// (구역 규칙은 이 두 경로를 건드리지 않는다 — 11-18 까지는 구역 규칙이 이 값을 금고용 느슨한 값으로 덮었다.)
const OWN_PAGE = { "content-type": "text/html; charset=utf-8", "cache-control": "no-store", "referrer-policy": "no-referrer",
  "x-frame-options": "DENY", "x-content-type-options": "nosniff",
  "content-security-policy": "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'" };

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const path = new URL(req.url).pathname;
    // Android App Links: lets AZET Pass for Android open the sign-up mail link (/redirect-connector.html#finish-signup…)
    if (path === "/.well-known/assetlinks.json") return Response.json(ASSET_LINKS);
    if (path === "/.well-known/apple-app-site-association") return Response.json(AASA);
    // 데스크톱 앱의 업데이트 주소: 피드 파일은 우리가 그대로 내주고, 설치 파일은 공개 릴리스로 보낸다.
    if (path.startsWith("/desktop/")) {
      const file = path.slice(9);
      if (!/^[A-Za-z0-9._-]+$/.test(file)) return new Response("not found", { status: 404 });
      const from = `https://github.com/azet-llc/azet-pass/releases/download/${file.endsWith(".yml") ? FEED_RELEASE : desktopTag(file)}/${file}`;
      if (!file.endsWith(".yml")) return Response.redirect(from, 302);
      const feed = await fetch(from, { cf: { cacheTtl: 300 } } as RequestInit);
      return new Response(feed.ok ? feed.body : "not found", { status: feed.ok ? 200 : 404, headers: { "content-type": "text/yaml; charset=utf-8", "cache-control": "public, max-age=300" } });
    }
    if (path === "/invite-og-2.jpg") return new Response(INVITE_OG, { headers: { "content-type": "image/jpeg", "cache-control": "public, max-age=86400" } });
    if (path === "/invite" || path === "/invite/") return new Response(await invitePage(), { headers: OWN_PAGE });
    if (path === "/team" || path === "/team/") return new Response(TEAM, { headers: OWN_PAGE });
    if (!env.INTERNAL_KEY) return new Response("unavailable", { status: 503 });
    const h = new Headers(req.headers);
    h.delete("Cookie");
    h.set("X-Azet-Internal", env.INTERNAL_KEY);
    const res = await env.BACKEND.fetch(new Request(req, { headers: h }));
    if (res.status === 101 || res.webSocket) return res;
    const out = new Response(res.body, res);
    const set = (k: string, v: string) => out.headers.has(k) || out.headers.set(k, v);
    set("Strict-Transport-Security", "max-age=31536000; includeSubDomains");
    set("X-Content-Type-Options", "nosniff");
    return out;
  },
} satisfies ExportedHandler<Env>;
