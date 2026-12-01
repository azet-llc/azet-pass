// 공개 프런트(게이트웨이) — 오너 09-22 프런트/백엔드 분리 표준(~/.claude/rules/cloudflare-front-back-split.md).
// 데이터 바인딩·외부 키 없음. 웹 금고(../public/web-vault)는 Worker 를 거치지 않고 나가고, /api·/identity·/notifications·/icons 만 쿠키를 지우고(서버는 쿠키를 쓰지 않는다 — 토큰은 Authorization)
// 내부 키 헤더를 붙여 서비스 바인딩(BACKEND = 비공개 azet-pass)으로 그대로 넘긴다. 백엔드가 정한 헤더는 덮지 않고 HSTS·nosniff 만 채운다. 알림 웹소켓(101)은 그대로 돌려준다.
// The team page (AI agent access log and access settings): one self-contained file, talks to /api only.
import TEAM from "./team.html";
// The picture KakaoTalk, SMS and mail show beside an invite link (1200x630).
import INVITE_OG from "./invite-og-2.jpg";
// The character on the invite page (same as on the preview card).
import INVITE_HERO from "./invite-hero.jpg";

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
const INVITE = `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover"><meta name="theme-color" content="#9CBBFA">
<title>AZET Pass 초대장</title><meta property="og:type" content="website"><meta property="og:site_name" content="AZET Pass"><meta property="og:title" content="초대장이 도착했어요 · AZET Pass"><meta property="og:description" content="가족이 비밀번호를 공유했어요. 누르면 앱에서 바로 열리고, 앱이 없으면 여기서 바로 가입돼요."><meta property="og:image" content="https://pass.azet.io/invite-og-2.jpg"><meta property="og:image:width" content="1200"><meta property="og:image:height" content="630"><meta name="twitter:card" content="summary_large_image">
<style>
*{box-sizing:border-box}html,body{margin:0;min-height:100%;background:#9CBBFA}
body{font:17px/1.5 -apple-system,BlinkMacSystemFont,"Apple SD Gothic Neo","Pretendard",system-ui,sans-serif;color:#0d0d0d;-webkit-font-smoothing:antialiased}
.top{max-width:460px;margin:0 auto;padding:max(20px,env(safe-area-inset-top)) 24px 0;display:flex;align-items:center;gap:10px;font-weight:800;font-size:18px;letter-spacing:-.3px}
.top svg{width:30px;height:30px}
.hero{display:flex;justify-content:center;padding:22px 0 0}
.ring{width:232px;height:232px;border-radius:50%;border:7px solid #fff;overflow:hidden;background:#9CBBFA;box-shadow:0 18px 40px rgba(23,52,120,.18);animation:pop .7s cubic-bezier(.2,1.4,.4,1) both}
.ring img{width:100%;height:100%;object-fit:cover;display:block}
.sheet{max-width:460px;margin:-36px auto 0;background:#fff;border-radius:32px 32px 0 0;padding:58px 24px max(28px,env(safe-area-inset-bottom));min-height:calc(100vh - 270px)}
.kick{display:inline-block;font-size:14px;font-weight:700;color:#2f6fe8;background:#eef3ff;border-radius:999px;padding:6px 12px;margin:0 0 14px}
h1{font-size:30px;line-height:1.28;margin:0 0 12px;font-weight:800;letter-spacing:-1px;word-break:keep-all;animation:up .6s .1s both}
.d{font-size:16px;color:#5d6066;margin:0 0 22px;word-break:keep-all;animation:up .6s .18s both}
.who{display:flex;align-items:center;gap:12px;background:#F7F7F7;border-radius:20px;padding:14px 16px;margin:0 0 22px;animation:up .6s .24s both}
.who b{display:block;font-size:15px}.who span{display:block;font-size:13px;color:#7a7d83;word-break:break-all}
.av{flex:none;width:40px;height:40px;border-radius:50%;background:#0d0d0d;color:#fff;display:flex;align-items:center;justify-content:center;font-weight:800}
a.b{display:flex;align-items:center;justify-content:center;height:58px;margin:10px 0 0;border-radius:999px;background:#0d0d0d;color:#fff;text-decoration:none;font-weight:700;font-size:17px;letter-spacing:-.3px;transition:transform .12s}
a.b:active{transform:scale(.97)}a.s{background:#F2F2F2;color:#0d0d0d}a.t{background:none;color:#5d6066;height:46px;font-weight:600;font-size:15px}a[hidden],.who[hidden],.kick[hidden]{display:none}
.lock{display:flex;gap:8px;align-items:center;justify-content:center;margin:22px 0 0;font-size:13px;color:#8a8d93}
.lock svg{width:15px;height:15px;flex:none}
@keyframes pop{from{transform:scale(.6);opacity:0}}@keyframes up{from{transform:translateY(10px);opacity:0}}
@media (prefers-reduced-motion:reduce){*{animation:none!important}}
</style></head>
<body>
<div class="top"><svg viewBox="0 0 1024 1024" aria-hidden="true"><rect width="1024" height="1024" rx="230" fill="#0d0d0d"/><g transform="translate(512 536) scale(.82) translate(-512 -512)"><path d="M262 822 512 196 762 822" fill="none" stroke="#fff" stroke-width="104"/><circle cx="512" cy="612" r="66" fill="#2f6fe8"/><path d="M486 650h52l26 172h-104z" fill="#2f6fe8"/></g></svg>AZET Pass</div>
<div class="hero"><div class="ring"><img src="/invite-hero.jpg" alt=""></div></div>
<main class="sheet">
<p class="kick" id="k">초대장</p>
<h1 id="t">초대장이 도착했어요</h1>
<p class="d" id="d">가족이 AZET Pass로 비밀번호를 공유했어요.</p>
<div class="who" id="who" hidden><div class="av" id="av">A</div><div><b id="wn"></b><span id="we"></span></div></div>
<a class="b" id="open" href="#">앱에서 열기</a>
<a class="b s" id="web" href="/team">브라우저에서 바로 가입하기</a>
<a class="b s" id="get" href="https://apps.apple.com/app/id6823484052">iPhone 앱 받기</a>
<a class="b s" id="and" href="https://play.google.com/store/apps/details?id=io.azet.pass.lite">Android 앱 받기</a>
<a class="b t" id="have" href="/team">이미 계정이 있어요 · 로그인</a>
<div class="lock"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg><span id="sf">비밀번호는 내 기기에서만 열려요. AZET도 볼 수 없어요.</span></div>
</main>
<script>
var $=function(i){return document.getElementById(i)},ko=(navigator.language||'').indexOf('ko')==0;document.documentElement.lang=ko?'ko':'en';var h=location.hash,p=h.slice(1).split('.');
var T=ko?{}:{k:'Invitation',t:'You have an invitation',d:'Your family shared passwords with you on AZET Pass.',open:'Open in the app',web:'Sign up in the browser',get:'Get the iPhone app',and:'Get the Android app',have:'I already have an account · Sign in',sf:'Passwords open only on your devices. Not even AZET can read them.'};
for(var x in T)$(x)&&($(x).textContent=T[x]);
var u=navigator.userAgent,ios=/iPhone|iPad|iPod/.test(u)||(/Macintosh/.test(u)&&navigator.maxTouchPoints>1),droid=/Android/.test(u),phone=ios||droid,noIos=!!$('get').dataset.off;
$('open').href='azetpass://invite'+h;$('web').href='/team?new=1'+h;$('have').href='/team'+h;
// one clear next step per device: the app on a phone that has one, the browser everywhere else
if(!phone||(ios&&noIos)){$('open').hidden=true;$('web').className='b';$('get').hidden=noIos||!ios;$('and').hidden=!droid}
else{$('web').className='b s';$('get').hidden=!ios||noIos;$('and').hidden=!droid}
if(!phone){$('get').hidden=true;$('and').hidden=true}
if(p.length==3)fetch('/api/azet/invites/'+encodeURIComponent(p[1])+'/'+encodeURIComponent(p[2])).then(function(r){
 if(!r.ok){$('k').hidden=true;$('t').textContent=ko?'초대 링크가 만료됐어요':'This invite link has expired';$('d').textContent=ko?'보낸 분께 새 링크를 부탁해 주세요. 새 링크를 받으면 바로 열 수 있어요.':'Ask the person who sent it for a new link.';['open','web','get','and','have'].forEach(function(i){$(i).hidden=true});return}
 return r.json().then(function(v){
  var by=v.invitedBy,name=v.displayName;
  $('t').textContent=ko?(by?by+' 님이\\n비밀번호를 공유했어요':(name?name+' 님,\\n':'')+'초대장이 도착했어요'):(by?by+' shared passwords with you':(name?name+', you':'You')+' have an invitation');
  $('t').style.whiteSpace='pre-line';
  $('d').textContent=ko?'이 이메일로 받아요. 처음이라면 1분이면 가입돼요.':'It comes to this address. New here? Signing up takes a minute.';
  $('who').hidden=false;$('wn').textContent=name||v.email;$('we').textContent=v.email;$('av').textContent=(name||v.email||'A').trim().charAt(0).toUpperCase();
 })}).catch(function(){});
</script></body></html>`;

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
      // a 404 seen while a ship script swaps the feed file must not be kept (12-02: "not found" for 5 minutes)
      const feed = await fetch(from, { cf: { cacheTtlByStatus: { "200-299": 300, "300-599": 0 } } } as RequestInit);
      return new Response(feed.ok ? feed.body : "not found", { status: feed.ok ? 200 : 404, headers: { "content-type": "text/yaml; charset=utf-8", "cache-control": "public, max-age=300" } });
    }
    if (path === "/invite-hero.jpg") return new Response(INVITE_HERO, { headers: { "content-type": "image/jpeg", "cache-control": "public, max-age=86400" } });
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
