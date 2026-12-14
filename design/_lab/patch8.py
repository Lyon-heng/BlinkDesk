import io

p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()

nav_old = '<a href="#s04">桌面端</a><a href="#s05">规范</a><a href="#s06">图标</a>'
nav_new = '<a href="#s04">桌面端</a><a href="#s05">规范</a><a href="#s06">图标</a><a href="#s07">自适应</a>'
assert nav_old in s
s = s.replace(nav_old, nav_new, 1)

css_anchor = '/* —— 页脚 —— */'
css = '''/* ============================ 07 自适应 ============================ */
.tbl{position:relative;width:1024px;height:768px;flex:none;border-radius:22px;padding:12px;
  background:linear-gradient(160deg,#2A3444 0%,#0B0F15 16%,#05070B 70%,#111722 100%);
  box-shadow:var(--shadow-lg),0 0 0 1px rgba(255,255,255,.07) inset}
.tbl .screen{position:relative;width:100%;height:100%;border-radius:14px;overflow:hidden;
  background:var(--app-bg);display:flex}
.rail{width:248px;flex:none;border-right:1px solid var(--line);padding:18px 14px;display:flex;flex-direction:column;gap:2px;
  background:color-mix(in srgb,var(--surface) 50%,transparent)}
.rail .rb{display:flex;align-items:center;gap:9px;font-size:12.5px;font-weight:600;padding:0 6px 14px}
.rail .rb img{width:24px;height:24px;border-radius:7px}
.rail .rl{font-size:9px;letter-spacing:.12em;text-transform:uppercase;color:var(--text-3);padding:12px 8px 6px}
.rail .ri{display:flex;align-items:center;gap:10px;padding:9px 10px;border-radius:11px}
.rail .ri.on{background:var(--surface-2);box-shadow:inset 0 0 0 1px var(--line)}
.rail .ri .av{width:26px;height:26px;border-radius:8px;background:var(--surface-3);display:flex;align-items:center;justify-content:center;color:var(--text-2);flex:none}
.rail .ri .nm{display:block;font-size:11.5px;font-weight:500;color:var(--text)}
.rail .ri .mt{display:block;font-size:9px;color:var(--text-3);margin-top:1px;font-variant-numeric:tabular-nums}
.rail .ri .st{margin-left:auto;font-size:9px;color:var(--text-3);font-variant-numeric:tabular-nums}
.rail .ri.on .st{color:var(--accent)}
.rail .rf{margin-top:auto;display:flex;align-items:center;gap:8px;padding:12px 10px 4px;
  border-top:1px solid var(--line);font-size:11px;color:var(--text-2)}
.tmain{flex:1;padding:22px 24px;display:grid;grid-template-columns:minmax(0,1fr) 286px;gap:20px;min-width:0}
.tleft,.tright{display:flex;flex-direction:column;min-width:0;gap:12px}
.t-head{display:flex;align-items:center;gap:10px}
.t-head h3{font-size:19px;font-weight:600;margin:0;letter-spacing:-.01em}
.t-prev{position:relative;width:100%;aspect-ratio:16/10;border-radius:14px;overflow:hidden;
  border:1px solid var(--line);background:#05070B;box-shadow:0 18px 36px rgba(0,0,0,.45)}
.t-prev .desk{position:absolute;left:0;top:0;width:1350px;height:844px;transform:scale(.283);transform-origin:0 0}
.t-acts{display:flex;gap:10px}
.t-acts .btn{flex:1;height:40px;font-size:12px}
.tcard{border:1px solid var(--line);border-radius:14px;background:var(--surface);padding:14px}
.tcard .lb{display:flex;justify-content:space-between;align-items:baseline;font-size:9.5px;color:var(--text-3);letter-spacing:.04em}
.tcard .lb b{font-size:10.5px;color:var(--text);font-weight:600;letter-spacing:0}
.tcard .kv{display:flex;justify-content:space-between;font-size:10.5px;color:var(--text-3);padding:5px 0}
.tcard .kv b{color:var(--text);font-weight:500;font-variant-numeric:tabular-nums}
.tcard .sas{display:flex;align-items:center;justify-content:space-between;font-size:10.5px;color:var(--text-3)}
.tcard .sas b{font-family:var(--mono);font-size:16px;letter-spacing:.14em;color:var(--accent)}
.tpwd{height:34px;display:flex;align-items:center;padding:0 10px;font-size:13px;letter-spacing:.18em;
  color:var(--text-2);border:1px solid var(--line);border-radius:9px;background:var(--surface-2)}
.lnd{position:relative;width:844px;height:390px;flex:none;border-radius:26px;padding:8px;
  background:linear-gradient(160deg,#2A3444 0%,#0B0F15 20%,#05070B 75%,#111722 100%);
  box-shadow:var(--shadow-lg),0 0 0 1px rgba(255,255,255,.07) inset}
.lnd .screen{position:relative;width:100%;height:100%;border-radius:18px;overflow:hidden;background:#000}
.lnd .desk{position:absolute;left:103px;top:0;width:1350px;height:844px;transform:scale(.46);transform-origin:0 0}
.lnd-bar{position:absolute;left:50%;bottom:14px;transform:translateX(-50%);display:flex;align-items:center;gap:6px;
  padding:5px;border-radius:16px;background:rgba(7,11,17,.74);backdrop-filter:blur(20px) saturate(160%);
  border:1px solid rgba(255,255,255,.10);box-shadow:0 10px 26px rgba(0,0,0,.45);z-index:8}
.lnd-bar .seg3{display:flex;gap:2px}
.lnd-bar .seg3 button{height:28px;padding:0 12px;border:0;border-radius:11px;background:transparent;
  color:rgba(235,242,250,.55);font:inherit;font-size:10px;font-weight:500;cursor:pointer}
.lnd-bar .seg3 button.on{background:rgba(255,255,255,.13);color:#F3F8FD}
.lnd-bar .b{height:28px;padding:0 12px;border-radius:11px;border:1px solid rgba(255,255,255,.12);
  background:rgba(255,255,255,.06);color:var(--text);font:inherit;font-size:10px;cursor:pointer}
.lnd-bar .b.danger{color:#FF8A8A;border-color:rgba(255,107,107,.24);background:rgba(255,107,107,.08)}
''' + css_anchor
assert css_anchor in s
s = s.replace(css_anchor, css, 1)

desk = '''              <div class="desk">
                <div class="desk-bg"></div>
                <div class="win-desktop">
                  <div class="wt"><span class="tab">此电脑</span><span class="ctrls"><span>—</span><span>▢</span><span>✕</span></span></div>
                  <div class="wb">
                    <aside class="wside">
                      <div class="si on"><i></i>快速访问</div>
                      <div class="si"><i></i>桌面</div>
                      <div class="si"><i></i>下载</div>
                      <div class="grp">此电脑</div>
                      <div class="si"><i></i>系统 (C:)</div>
                    </aside>
                    <div class="wmain">
                      <div class="crumb">此电脑 › 最近使用</div>
                      <div class="grid">
                        <div class="file"><div class="fi"></div><div class="fn">设计稿_v3.fig</div><div class="fs">12.4 MB</div></div>
                        <div class="file"><div class="fi"></div><div class="fn">Q4 预算.xlsx</div><div class="fs">2.1 MB</div></div>
                        <div class="file"><div class="fi"></div><div class="fn">合同扫描.pdf</div><div class="fs">8.8 MB</div></div>
                        <div class="file"><div class="fi"></div><div class="fn">素材包</div><div class="fs">文件夹</div></div>
                      </div>
                    </div>
                  </div>
                </div>
                <div class="taskbar"><span class="tb start"><i></i><i></i><i></i><i></i></span><span class="tb"><i class="folder"></i></span><span class="tb"><i class="edge"></i></span><span class="tb"><i class="term"></i></span></div>
                <div class="systray"><svg class="i fill"><use href="#i-wifi"/></svg><svg class="i fill"><use href="#i-battery"/></svg><span>14:22</span></div>
              </div>
'''

section = '''  <!-- ==================== 07 自适应 ==================== -->
  <section class="section" id="s07" data-platform="all">
    <div class="sec-head">
      <div class="sec-no">07</div>
      <div class="sec-title">
        <h2>自适应 · 平板双栏与横屏远控</h2>
        <p>同一套组件，换的是骨架：≥600 dp 把「设备列表」和「详情」并排，手机横过来把画面铺满、控制收进一条底栏。控件不变，位置变。</p>
      </div>
    </div>

    <div class="stage" style="align-items:flex-start;gap:36px">
      <div class="tbl">
        <div class="screen">
          <aside class="rail">
            <div class="rb"><img src="assets/app-icon.svg" alt="">P2P Remote PC</div>
            <div class="rl">在线设备</div>
            <div class="ri on">
              <span class="av"><svg class="i sm"><use href="#i-monitor"/></svg></span>
              <span><span class="nm">DESKTOP-2F7K</span><span class="mt">192.168.1.24 · 12 ms</span></span>
              <span class="st">直连</span>
            </div>
            <div class="ri">
              <span class="av"><svg class="i sm"><use href="#i-monitor"/></svg></span>
              <span><span class="nm">STUDIO-R9</span><span class="mt">192.168.1.31 · 8 ms</span></span>
              <span class="st">直连</span>
            </div>
            <div class="ri">
              <span class="av"><svg class="i sm"><use href="#i-monitor"/></svg></span>
              <span><span class="nm">小新 Pro 13</span><span class="mt">Wi-Fi 5GHz · 34 ms</span></span>
              <span class="st">中继</span>
            </div>
            <div class="rl">已保存</div>
            <div class="ri">
              <span class="av"><svg class="i sm"><use href="#i-monitor"/></svg></span>
              <span><span class="nm">会议室主机</span><span class="mt">3 天前 · 需密码</span></span>
              <span class="st">离线</span>
            </div>
            <div class="ri">
              <span class="av"><svg class="i sm"><use href="#i-monitor"/></svg></span>
              <span><span class="nm">家里台式</span><span class="mt">2 周前 · 经中继</span></span>
              <span class="st">离线</span>
            </div>
            <div class="rf"><svg class="i sm"><use href="#i-sliders"/></svg>设置</div>
          </aside>

          <div class="tmain">
            <div class="tleft">
              <div class="t-head">
                <h3>DESKTOP-2F7K</h3>
                <span class="live-chip" style="margin-left:auto"><i class="d"></i>在线 · 局域网</span>
              </div>
              <div class="t-prev">
@@DESK@@              </div>
              <div class="t-acts">
                <button class="btn soft"><svg class="i sm"><use href="#i-paste"/></svg>粘贴口令</button>
                <button class="btn soft"><svg class="i sm"><use href="#i-keypad"/></svg>输入短码</button>
              </div>
              <button class="btn primary block" style="height:46px">连接这台电脑</button>
            </div>

            <div class="tright">
              <div class="tcard">
                <div class="lb" style="margin-bottom:6px"><b>本次会话</b><span>H.264 · 硬解</span></div>
                <div class="kv"><span>分辨率</span><b>2560 × 1600</b></div>
                <div class="kv"><span>往返延迟</span><b>12 ms</b></div>
                <div class="kv"><span>帧率</span><b>60 fps</b></div>
                <div class="kv"><span>码率</span><b>8.2 Mbps</b></div>
              </div>
              <div class="tcard">
                <div class="sas"><span>端到端核验码 SAS</span><b>4821</b></div>
              </div>
              <div class="tcard">
                <div class="lb" style="margin-bottom:8px"><b>连接密码</b><span>已缓存</span></div>
                <div class="tpwd">••••••••</div>
              </div>
              <div class="tip" style="margin:0;padding-top:2px">
                <svg class="i"><use href="#i-shield"/></svg>
                <span>连接前核对两端 SAS 四位码一致。不一致说明链路可能被替换。</span>
              </div>
            </div>
          </div>
        </div>
      </div>

      <div class="notes">
        <h3>Design notes</h3>
        <div class="n-item"><b>01</b><p><strong>600 dp 不是放大版手机。</strong>把「选设备」和「连设备」拆成两栏：左边永远是列表，右边永远是详情，横竖屏都不用跳页。</p></div>
        <div class="n-item"><b>02</b><p><strong>左栏固定 248。</strong>够放三行设备信息（名字 / 地址 / 延迟），再宽就是浪费；超过 1000 dp 才加第二级分组。</p></div>
        <div class="n-item"><b>03</b><p><strong>右栏只放"这一次"。</strong>SAS、分辨率、密码、延迟，全部是本次连接的参数，切换设备时整栏跟着换，不留上一台的信息。</p></div>
        <div class="spec-table">
          <div class="spec-row"><span>断点</span><span>≥600 dp 双栏</span></div>
          <div class="spec-row"><span>左栏宽度</span><span>248 px</span></div>
          <div class="spec-row"><span>右栏宽度</span><span>286 px</span></div>
          <div class="spec-row"><span>预览比例</span><span>16 : 10</span></div>
        </div>
      </div>
    </div>

    <div class="stage" style="align-items:flex-start;gap:36px;margin-top:56px">
      <div>
        <div class="lnd">
          <div class="screen">
@@DESK@@            <div class="pills-top" style="top:12px;left:12px;right:12px">
              <div class="link-pill">
                <span class="dot"></span>
                <span class="txt"><span class="t1">局域网直连</span><span class="t2">H.264 · 12 ms · 60 fps</span></span>
              </div>
              <div class="ctrl-pill">
                <button aria-label="快捷面板"><svg class="i"><use href="#i-menu"/></svg></button>
                <button aria-label="虚拟键盘"><svg class="i"><use href="#i-keyboard"/></svg></button>
                <span class="sep"></span>
                <button class="danger" aria-label="断开"><svg class="i"><use href="#i-close"/></svg></button>
              </div>
            </div>
            <div class="lnd-bar">
              <div class="seg3"><button>触屏</button><button class="on">触控板</button><button>键盘</button></div>
              <button class="b">左键</button>
              <button class="b">右键</button>
              <button class="b danger">断开</button>
            </div>
          </div>
        </div>
        <div class="caption">横屏 844 × 390：画面铺满，控制收进底栏一条。</div>
      </div>

      <div class="notes">
        <h3>Design notes</h3>
        <div class="n-item"><b>01</b><p><strong>横屏只做一件事：看画面。</strong>16:10 的画面在 2.16:1 的屏幕上必然留黑边，与其拉伸，不如把黑边让给控制条。</p></div>
        <div class="n-item"><b>02</b><p><strong>底栏一条，最多五件。</strong>模式切换 + 左右键 + 断开，再多就会挡住画面下缘。分辨率、帧率这些收进右侧抽屉。</p></div>
        <div class="n-item"><b>03</b><p><strong>状态胶囊跟着走。</strong>左上只读、右上操作，和竖屏同一套组件、同一套位置逻辑，只是间距收 4 dp。</p></div>
        <div class="spec-table">
          <div class="spec-row"><span>画面占比</span><span>621 × 388（居中留边）</span></div>
          <div class="spec-row"><span>底栏高度</span><span>38 px</span></div>
          <div class="spec-row"><span>胶囊间距</span><span>8 px → 4 px</span></div>
        </div>
      </div>
    </div>
  </section>

'''
section = section.replace('@@DESK@@', desk)

foot = '  <footer class="foot">'
assert foot in s
s = s.replace(foot, section + foot, 1)

io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
