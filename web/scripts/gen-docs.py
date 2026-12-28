"""Turns the documentation (site/src/content/docs) into the pages the public site shows at #/docs.

Run it from web/ after editing the documentation: python3 scripts/gen-docs.py (needs `pip install markdown`).
Pictures and the model and dependency tables stay in the online documentation, which the pages link to.
"""
import re,json,shutil,html
from pathlib import Path
import markdown
R=Path('../site/src/content/docs');O=Path('src/site/docs-pages.json')
cfg=Path('../site/astro.config.mjs').read_text()
nav=[]
for m in re.finditer(r"label: '([^']+)',\s*(?:collapsed: true,\s*)?items: \[(.*?)\]\s*,?\s*\}",cfg,re.S):
    items=re.findall(r"'([\w/-]+)'",m[2])
    if 'autogenerate' in m[2]: items=['tools/index']+sorted(f'tools/{p.stem}' for p in (R/'tools').glob('*.md') if p.stem!='index')
    nav.append([m[1],items])
slug=lambda s:re.sub(r'[^\w\- ]','',s.lower()).strip().replace(' ','-')
def attrs(s): return dict(re.findall(r'(\w+)="([^"]*)"',s))
def mdx(t):
    t=re.sub(r'^import .*$','',t,flags=re.M)
    t=re.sub(r'<Image[^>]*?/>','',t,flags=re.S)
    t=re.sub(r'<(ModelTable|DependencyTable)\s*/>','[See the full table in the online documentation](https://docs.dogubako.app/app/engines-and-models/).',t)
    t=re.sub(r'</?CardGrid[^>]*>','',t)
    t=re.sub(r'<LinkCard(.*?)/>',lambda m:(lambda a:f"\n- [{a.get('title')}]({a.get('href')}): {a.get('description','')}\n")(attrs(m[1])),t,flags=re.S)
    t=re.sub(r'<Card(.*?)>(.*?)</Card>',lambda m:f"\n**{attrs(m[1]).get('title')}**\n\n{re.sub(r'(?m)^ +','',m[2])}\n",t,flags=re.S)
    return t
def link(m):
    u=html.unescape(m[1])
    if u.startswith('/'):
        p,_,a=u.partition('#');p=p.strip('/')
        if p=='tools': p='tools/index'
        if '.' in p.split('/')[-1]: return f'href="https://docs.dogubako.app/{p}" target="_blank" rel="noopener"'
        assert (R/f'{p}.md').exists() or (R/f'{p}.mdx').exists(),u
        return f'href="#/docs/{p}{"?at="+a if a else ""}"'
    if u.startswith('#'): return f'data-at="{u[1:]}" href="{m[1]}"'
    return f'href="{m[1]}" target="_blank" rel="noopener"'
def nest(b):
    """What belongs to a list item is indented by two or three spaces in the docs. python-markdown wants four, eight
    for code (it knows no fences inside a list), and a blank line before the next item after a nested paragraph."""
    out=[];fence=None;gap=False
    for l in b.split('\n'):
        bare=l.lstrip(' ');pad=len(l)-len(bare)
        if bare.startswith('```'):
            if fence is None:
                fence=pad
                if pad: out.append('');continue
            else:
                was,fence=fence,None
                if was: out.append('');gap=True;continue
        elif fence is not None:
            if fence and bare: l='        '+l[min(fence,pad):]
        elif not bare: gap=True
        elif 2<=pad<=3: l='    '+bare
        elif not pad:
            if gap and re.match(r'([-*]|\d+\.) ',l) and out[-1].strip(): out.append('')
            gap=False
        out.append(l)
    return '\n'.join(out)
meta={};bad=[];pages={}
for g,items in nav:
    for s in items:
        p=R/f'{s}.md'
        if not p.exists(): p=R/f'{s}.mdx'
        t=p.read_text();_,fm,b=t.split('---\n',2)
        title=re.search(r'^title: (.*)$',fm,re.M)[1].strip('"\'');desc=(re.search(r'^description: (.*)$',fm,re.M) or [0,''])[1].strip('"\'')
        if p.suffix=='.mdx': b=mdx(b)
        b=re.sub(r'!\[[^\]]*\]\([^)]*assets[^)]*\)','',b)
        b=re.sub(r'^:::(\w+)(?:\[(.*?)\])?\n(.*?)^:::$',lambda m:f'<div class="dc-note" markdown="1">\n\n{"**"+m[2]+"**" if m[2] else ""}\n\n{m[3]}\n</div>',b,flags=re.S|re.M)
        b=nest(b)
        b=re.sub(r'(?m)^(?![-*\d#>|\s`])(.+)\n(?=[-*] )',r'\1\n\n',b)
        h=markdown.markdown(b,extensions=['tables','fenced_code','toc','md_in_html','sane_lists'],extension_configs={'toc':{'slugify':lambda v,sep:slug(v)}},output_format='html5')
        h=re.sub(r'href="([^"]*)"',link,h)
        h=h.replace('<table>','<div class="dc-table"><table>').replace('</table>','</table></div>')
        if re.search(r'```|<[A-Z]\w+[ />]|:::',re.sub(r'<pre>.*?</pre>|<code>.*?</code>','',h,flags=re.S)): bad.append(s)
        toc=[[html.unescape(re.sub('<[^>]+>','',m[2])),m[1]] for m in re.finditer(r'<h2 id="([^"]+)">(.*?)</h2>',h,re.S)]
        pages[s]={'title':title,'desc':desc,'html':h,'toc':toc}
        meta[s]=title
Path('src/site/docs-nav.json').write_text(json.dumps([[g,[[s,meta[s]] for s in i]] for g,i in nav],indent=1))
print(len(meta),'pages','needs a look:',bad, O.write_text(json.dumps(pages))//1024,'KB')
