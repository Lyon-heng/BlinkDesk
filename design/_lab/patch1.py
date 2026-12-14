import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()

row1 = '''                      <div class="file"><div class="fi"></div><div class="fn">会议纪要.docx</div><div class="fs">364 KB</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">架构图.png</div><div class="fs">1.2 MB</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">安装包.exe</div><div class="fs">96.5 MB</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">备份</div><div class="fs">文件夹</div></div>
'''
old = '''                      <div class="file"><div class="fi"></div><div class="fn">素材包</div><div class="fs">文件夹</div></div>
'''
s = s.replace(old, old + row1, 1)

row2 = '''                      <div class="file"><div class="fi"></div><div class="fn">素材包</div><div class="fs">文件夹</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">设计稿_v1.fig</div><div class="fs">6.8 MB</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">报价单.xlsx</div><div class="fs">540 KB</div></div>
                      <div class="file"><div class="fi"></div><div class="fn">备份</div><div class="fs">文件夹</div></div>
'''
old2 = '''                      <div class="file"><div class="fi"></div><div class="fn">合同扫描.pdf</div><div class="fs">8.8 MB</div></div>
'''
s = s.replace(old2, old2 + row2, 1)

s = s.replace('<span>触屏模式</span>', '<span>触控板</span>')
io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
