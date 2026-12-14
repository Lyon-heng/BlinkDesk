import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()

# 1) add recent authorizations card before the tip
anchor = '''          <div class="tip">
            <svg class="i"><use href="#i-shield"/></svg>'''
auth = '''          <div class="auth">
            <div class="ah">最近授权</div>
            <div class="ar"><span class="d"></span><b>Xiaomi 15</b><span class="when">本次 · 控制中</span></div>
            <div class="ar off"><span class="d"></span><b>iPhone 15</b><span class="when">昨天 22:41 · 已断开</span></div>
          </div>

'''
assert anchor in s
s = s.replace(anchor, auth + anchor, 1)

# 2) CSS for auth
css_anchor = '.tip{display:flex;gap:8px;margin-top:auto;padding-top:18px;font-size:10.5px;color:var(--text-3);line-height:1.6}'
css = '''.auth{margin-top:auto;border:1px solid var(--line);border-radius:14px;background:var(--surface);padding:12px 14px 8px}
.auth .ah{font-size:9px;letter-spacing:.12em;text-transform:uppercase;color:var(--text-3);margin-bottom:5px}
.ar{display:flex;align-items:center;gap:9px;padding:6px 0;font-size:11px;color:var(--text-2)}
.ar .d{width:5px;height:5px;border-radius:50%;background:var(--accent);flex:none}
.ar.off .d{background:var(--text-3)}
.ar b{font-weight:500;color:var(--text)}
.ar .when{margin-left:auto;font-size:9.5px;color:var(--text-3);font-variant-numeric:tabular-nums}
''' + css_anchor
assert css_anchor in s
s = s.replace(css_anchor, css, 1)

# 3) stub -> structured mini window
old_stub = '''.capsule-stage .stub{position:absolute;left:34px;top:34px;width:210px;height:118px;border-radius:8px;
  background:rgba(246,248,252,.92);box-shadow:0 18px 40px rgba(0,0,0,.4)}
.capsule-stage .stub::before{content:"";position:absolute;left:0;right:0;top:0;height:22px;border-radius:8px 8px 0 0;background:#EDF0F5}
.capsule-stage .stub::after{content:"";position:absolute;left:12px;top:34px;width:92px;height:6px;border-radius:3px;background:#D5DCE7;
  box-shadow:0 14px 0 #E2E7EE, 0 28px 0 #E2E7EE, 0 42px 0 #E2E7EE}'''
new_stub = '''.capsule-stage .stub{position:absolute;left:34px;top:44px;width:216px;height:122px;border-radius:8px;overflow:hidden;
  background:#0E1722;border:1px solid rgba(255,255,255,.14);box-shadow:0 18px 40px rgba(0,0,0,.5);
  display:flex;flex-direction:column}
.capsule-stage .stub .st-title{height:20px;flex:none;display:flex;align-items:center;gap:4px;padding:0 8px;background:#172230;border-bottom:1px solid rgba(255,255,255,.08)}
.capsule-stage .stub .st-title i{width:5px;height:5px;border-radius:50%;background:rgba(255,255,255,.18)}
.capsule-stage .stub .st-body{flex:1;display:flex}
.capsule-stage .stub .st-side{width:46px;flex:none;background:#121C28;border-right:1px solid rgba(255,255,255,.06);padding:8px 6px}
.capsule-stage .stub .st-side i{display:block;height:4px;border-radius:2px;background:rgba(255,255,255,.13);margin-bottom:6px}
.capsule-stage .stub .st-side i:first-child{background:rgba(53,224,161,.35)}
.capsule-stage .stub .st-main{flex:1;padding:9px 9px;display:grid;grid-template-columns:1fr 1fr;gap:6px}
.capsule-stage .stub .st-main i{display:block;height:100%;min-height:26px;border-radius:3px;background:rgba(255,255,255,.07);border:1px solid rgba(255,255,255,.06)}'''
assert old_stub in s
s = s.replace(old_stub, new_stub, 1)

old_markup = '''          <div class="stub"></div>'''
new_markup = '''          <div class="stub">
            <div class="st-title"><i></i><i></i><i></i></div>
            <div class="st-body">
              <span class="st-side"><i></i><i></i><i></i><i></i><i></i></span>
              <span class="st-main"><i></i><i></i><i></i><i></i></span>
            </div>
          </div>'''
assert old_markup in s
s = s.replace(old_markup, new_markup, 1)

io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
