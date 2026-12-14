import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()

# drop 自定义 chip in settings resolution group
old = '''                  <span class="s-chip on">2560×1600</span><span class="s-chip">自定义</span>'''
new = '''                  <span class="s-chip on">2560×1600</span>'''
assert old in s
s = s.replace(old, new, 1)

# diagnostics: single row
old2 = '''                <div class="set-item">
                  <div><div class="t">导出诊断日志</div><div class="s">最近 24 小时 · 不含画面与剪贴板内容</div></div>
                  <div class="right"><span class="act">导出</span></div>
                </div>'''
assert old2 in s
s = s.replace(old2, '', 1)

# groups must not shrink
s = s.replace('.set-group{', '.set-group{flex:none;', 1)
io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
