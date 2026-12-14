import io
p = r'G:\远程连接\design\ui-preview.html'
s = io.open(p, encoding='utf-8').read()

old = '''                <div class="field"><label>用户名 / 凭据</label><div class="inp"><span class="ph">留空则使用服务器签发的临时凭据</span></div></div>'''
new = '''                <div class="fnote">用户名 / 凭据留空时，由服务器签发临时凭据</div>'''
assert old in s
s = s.replace(old, new, 1)

s = s.replace('.settings-body{flex:1;overflow:hidden;padding:0 18px 14px;display:flex;flex-direction:column;gap:12px}',
              '.settings-body{flex:1;overflow:hidden;padding:0 18px 12px;display:flex;flex-direction:column;gap:10px}')
s = s.replace('.set-chips{display:flex;flex-wrap:wrap;gap:6px;padding:0 14px 14px}',
              '.set-chips{display:flex;flex-wrap:wrap;gap:5px;padding:0 14px 11px}')
s = s.replace('.s-chip{padding:6px 10px;border-radius:9px;font-size:10.5px;',
              '.s-chip{padding:5px 8px;border-radius:9px;font-size:10px;')
s = s.replace('.field{padding:10px 14px 12px}', '.field{padding:9px 14px 11px}')
s = s.replace('.set-item{padding:10px 14px;display:flex;align-items:center;gap:12px;min-height:48px}',
              '.set-item{padding:9px 14px;display:flex;align-items:center;gap:12px;min-height:46px}')
s = s.replace('.field .inp .ph{color:var(--text-3)}',
              '.field .inp .ph{color:var(--text-3)}\n.fnote{padding:7px 14px 0;font-size:9.5px;color:var(--text-3);line-height:1.5}')
io.open(p, 'w', encoding='utf-8').write(s)
print('ok')
