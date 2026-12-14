import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()

s = s.replace('.t-recent{margin-top:auto;', '.t-recent{margin-top:14px;', 1)
s = s.replace('.lnd .desk{position:absolute;left:103px;top:0;width:1350px;height:844px;transform:scale(.46);transform-origin:0 0}',
              '.lnd .desk{position:absolute;left:117px;top:1px;width:1350px;height:844px;transform:scale(.44);transform-origin:0 0}', 1)

old = '''                <div class="tr-row"><span class="d"></span><span class="nm">会议室主机</span><span class="mt">3 天前 · 12 分钟</span><span class="rt">中继</span></div>'''
new = '''                <div class="tr-row"><span class="d"></span><span class="nm">会议室主机</span><span class="mt">3 天前 · 12 分钟</span><span class="rt">中继</span></div>
                <div class="tr-row"><span class="d"></span><span class="nm">家里台式</span><span class="mt">2 周前 · 4 分钟</span><span class="rt">中继</span></div>'''
assert old in s
s = s.replace(old, new, 1)
io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
