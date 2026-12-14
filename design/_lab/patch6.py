import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()
help_block = '''            <div class="help">
              <svg class="i"><use href="#i-info"/></svg>
              <span>找不到电脑？确认被控端已启动并允许局域网发现；跨网会在 15 秒内自动尝试中继。</span>
            </div>

'''
assert help_block in s
s = s.replace(help_block, '', 1)
io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
