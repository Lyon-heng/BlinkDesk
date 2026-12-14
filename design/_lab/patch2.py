import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()
bad = '''                      <div class="file"><div class="fi"></div><div class="fn">设计稿_v1.fig</div><div class="fs">6.8 MB</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">报价单.xlsx</div><div class="fs">540 KB</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">备份</div><div class="fs">文件夹</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">素材包</div><div class="fs">文件夹</div></div>
'''
assert bad in s, 'pattern missing'
s = s.replace(bad, '', 1)
io.open(p, 'w', encoding='utf-8').write(s)
print('removed duplicate row')
