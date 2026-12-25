/**
 * RustTable 내보내기: 지금 보고 있는 탭의 CoC 7판 시트를 JSON으로 바꿉니다.
 * 이 문서만 읽고, 문서를 고치거나 다른 곳으로 보내지 않습니다.
 * @OnlyCurrentDoc
 */
const LABELS = /*LABELS*/{};

function onOpen() {
  SpreadsheetApp.getUi().createMenu('RustTable').addItem('캐릭터 JSON 만들기', 'exportCharacter').addToUi();
}

function exportCharacter() {
  const book = SpreadsheetApp.getActiveSpreadsheet();
  const out = readSheet(book.getActiveSheet().getDataRange().getDisplayValues());
  // 'RustTable' 탭에 항목과 값을 두 열로 적어 두면 그 값이 먼저다.
  const manual = book.getSheetByName('RustTable');
  if (manual) readTable(manual.getDataRange().getDisplayValues(), out);
  const json = JSON.stringify(out, null, 2);
  const safe = json.replace(/&/g, '&amp;').replace(/</g, '&lt;');
  const html = '<p style="font:14px sans-serif">값이 맞는지 확인한 뒤 복사해서 RustTable에 붙여 넣으세요.</p>' +
    '<textarea id="t" style="width:100%;height:330px;font:12px monospace">' + safe + '</textarea>' +
    '<p><button onclick="var t=document.getElementById(\'t\');t.select();document.execCommand(\'copy\');this.textContent=\'복사했습니다\'">복사</button></p>';
  SpreadsheetApp.getUi().showModalDialog(HtmlService.createHtmlOutput(html).setWidth(560).setHeight(460), 'RustTable 캐릭터 JSON');
}

function norm(s) { return String(s).toLowerCase().replace(/[^\p{L}\p{N}]/gu, ''); }

/** 칸의 글자가 아는 항목이면 [이름, 종류]를 돌려준다. */
function known(cell) {
  const s = String(cell).trim();
  if (!s || s.length > 40) return null;
  if (LABELS[norm(s)]) return LABELS[norm(s)];
  // "근력(STR)", "근력\nSTR" 처럼 둘을 함께 적은 것
  for (const part of s.split(/[\n(（)）\/]/)) {
    const hit = LABELS[norm(part)];
    if (hit && hit[1] !== '글' && !/^(사격|근접전|언어|과학|예술|공예|생존술|조종|비행기)/.test(s)) return hit;
  }
  return null;
}

/** 사격(석궁)처럼 전문 분야를 적은 기능. */
function special(cell) { return /^(사격|근접전|언어|과학|예술|공예|예술\/공예|생존술|조종)\s*[(（:].+/.test(String(cell).trim()); }

function num(cell) {
  const m = String(cell).trim().match(/^\(?([+-]?\d+)(\.0+)?\s*%?\)?$/);
  return m ? parseInt(m[1], 10) : null;
}

/** 오른쪽으로 이어진 숫자들. 다른 글자를 만나면 멈춘다. */
function numbersRight(rows, r, c, name) {
  const got = [];
  for (let i = c + 1, blank = 0; i < rows[r].length && blank < 8; i++) {
    const s = String(rows[r][i]).trim();
    if (!s || /^(true|false|\/|:|%|□|☐|☑)$/i.test(s)) { blank++; continue; }
    const pair = s.match(/^(\d+)\s*\/\s*(\d+)$/);
    if (pair) { got.push(+pair[1], +pair[2]); continue; }
    const n = num(s);
    if (n !== null) { got.push(n); blank = 0; continue; }
    const k = known(s);
    if (got.length === 0 && k && k[0] === name) continue;
    break;
  }
  return got;
}

function numbersBelow(rows, r, c) {
  const got = [];
  for (let i = r + 1; i < rows.length && i <= r + 3; i++) {
    const n = num(rows[i][c]);
    if (n === null) { if (got.length || String(rows[i][c]).trim()) break; continue; }
    got.push(n);
  }
  return got;
}

function textNear(rows, r, c) {
  for (let i = c + 1; i < rows[r].length && i <= c + 8; i++) {
    const s = String(rows[r][i]).trim();
    if (s) { if (known(s) || special(s)) break; return s; }
  }
  const below = r + 1 < rows.length ? String(rows[r + 1][c]).trim() : '';
  return below && !known(below) && !special(below) ? below : '';
}

function readSheet(rows) {
  const out = { '기능': {} };
  const put = (o, k, v) => { if (!(k in o)) o[k] = v; };
  for (let r = 0; r < rows.length; r++) {
    for (let c = 0; c < rows[r].length; c++) {
      const cell = String(rows[r][c]).trim();
      if (!cell || num(cell) !== null) continue;
      const hit = known(cell);
      if (hit && hit[1] === '글') {
        const t = textNear(rows, r, c);
        if (t) put(out, hit[0], t);
        continue;
      }
      let n = numbersRight(rows, r, c, hit ? hit[0] : '');
      if (!n.length && hit) n = numbersBelow(rows, r, c);
      if (!n.length) continue;
      // 값, 절반, 5분의 1이 나란하거나 기본치, 직업, 관심, 합계가 나란한 두 방식 모두 가장 큰 수가 최종값이다.
      const top = Math.max.apply(null, n);
      if (hit && hit[1] === '현재/최대') put(out, hit[0], n.length > 1 ? n[0] + '/' + top : top);
      else if (hit) put(out, hit[0], top);
      else if (special(cell) || (n.length >= 3 && n[1] === Math.floor(n[0] / 2) && n[2] === Math.floor(n[0] / 5) && n[0] > 0 && cell.length <= 40)) put(out['기능'], cell, top);
    }
  }
  return out;
}

function readTable(rows, out) {
  for (const row of rows) {
    const key = String(row[0] || '').trim();
    const value = String(row[1] || '').trim();
    if (!key || !value) continue;
    const hit = known(key);
    if (hit) out[hit[0]] = value; else if (num(value) !== null) out['기능'][key] = value;
  }
}
