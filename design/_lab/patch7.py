import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()
anchor = '''            <div class="dsec">
              <div class="dbtns">
                <button class="dbtn"><svg class="i"><use href="#i-refresh"/></svg>重启</button>'''
add = '''            <div class="dsec">
              <div class="lb"><b>解码</b><span>硬件加速</span></div>
              <div class="chips"><span class="chip">自动</span><span class="chip on">H.265 · 硬解</span><span class="chip">H.264</span></div>
            </div>

'''
assert anchor in s
s = s.replace(anchor, add + anchor, 1)
io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
