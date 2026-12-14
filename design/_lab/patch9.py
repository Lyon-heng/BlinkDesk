import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()

# 1) scale wrapper so the 1024 frame + notes fit in one row
s = s.replace('.tbl{position:relative;width:1024px;height:768px;',
              '.tbl-wrap{width:942px;height:707px;flex:none}\n.tbl{transform:scale(.92);transform-origin:0 0;position:relative;width:1024px;height:768px;', 1)

old_wrap = '''      <div class="tbl">
        <div class="screen">'''
new_wrap = '''      <div class="tbl-wrap">
      <div class="tbl">
        <div class="screen">'''
assert old_wrap in s
s = s.replace(old_wrap, new_wrap, 1)

old_close = '''          </div>
        </div>
      </div>

      <div class="notes">
        <h3>Design notes</h3>
        <div class="n-item"><b>01</b><p><strong>600 dp 不是放大版手机。</strong>'''
new_close = '''          </div>
        </div>
      </div>
      </div>

      <div class="notes">
        <h3>Design notes</h3>
        <div class="n-item"><b>01</b><p><strong>600 dp 不是放大版手机。</strong>'''
assert old_close in s
s = s.replace(old_close, new_close, 1)

# 2) fill the left column with recent sessions
anchor = '''              <button class="btn primary block" style="height:46px">连接这台电脑</button>
            </div>'''
add = '''              <button class="btn primary block" style="height:46px">连接这台电脑</button>

              <div class="t-recent">
                <div class="lb"><b>最近会话</b><span>3 条</span></div>
                <div class="tr-row"><span class="d on"></span><span class="nm">DESKTOP-2F7K</span><span class="mt">今天 14:22 · 32 分钟</span><span class="rt">直连</span></div>
                <div class="tr-row"><span class="d"></span><span class="nm">STUDIO-R9</span><span class="mt">昨天 21:08 · 1 小时</span><span class="rt">直连</span></div>
                <div class="tr-row"><span class="d"></span><span class="nm">会议室主机</span><span class="mt">3 天前 · 12 分钟</span><span class="rt">中继</span></div>
              </div>
            </div>'''
assert anchor in s
s = s.replace(anchor, add, 1)

css_anchor = '/* ============================ 07 自适应 ============================ */'
css = css_anchor + '''
.t-recent{margin-top:auto;border-top:1px solid var(--line);padding-top:12px;display:flex;flex-direction:column;gap:2px}
.t-recent .lb{display:flex;justify-content:space-between;align-items:baseline;font-size:9.5px;color:var(--text-3);letter-spacing:.04em;margin-bottom:6px}
.t-recent .lb b{font-size:10.5px;color:var(--text);font-weight:600;letter-spacing:0}
.t-recent .tr-row{display:flex;align-items:center;gap:9px;padding:7px 0;font-size:11px;border-bottom:1px solid var(--line)}
.t-recent .tr-row:last-child{border-bottom:0}
.t-recent .d{width:5px;height:5px;border-radius:50%;background:var(--text-3);flex:none}
.t-recent .d.on{background:var(--accent)}
.t-recent .nm{font-weight:500;color:var(--text)}
.t-recent .mt{color:var(--text-3);font-size:9.5px;font-variant-numeric:tabular-nums}
.t-recent .rt{margin-left:auto;color:var(--text-3);font-size:9.5px}
'''
s = s.replace(css_anchor, css, 1)

io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
