// Turns the SVG diagrams into the PNG files that the documentation shows.
// PNG, because some viewers (a chat app on a phone, for example) do not draw SVG files.
//
//     python3 tools/diagrams/diagrams.py     writes tools/diagrams/svg/*.svg
//     python3 tools/diagrams/waterfalls.py   writes tools/diagrams/svg/wf-*.svg
//     python3 tools/diagrams/antennas.py     writes tools/diagrams/svg/ant-*.svg
//     node tools/diagrams/render.js          writes docs/assets/how/*.png (needs Playwright)
//     python3 tools/diagrams/shrink.py       fewer colours, so the files stay small (needs Pillow)
//     python3 tools/diagrams/check.py --fix  puts the descriptions into the pages, then checks all
const { chromium } = require('playwright');
const fs = require('fs');
const path = require('path');

const from = path.join(__dirname, 'svg');
const to = path.join(__dirname, '..', '..', 'docs', 'assets', 'how');

(async () => {
  const browser = await chromium.launch();
  // Twice the drawn size, so the text stays sharp when it is enlarged on a phone.
  const page = await browser.newPage({ deviceScaleFactor: 2 });
  for (const file of fs.readdirSync(from).filter((f) => f.endsWith('.svg'))) {
    const svg = fs.readFileSync(path.join(from, file), 'utf8');
    await page.setContent(`<body style="margin:0">${svg.replace('<svg ', '<svg style="display:block" ')}</body>`);
    await page.locator('svg').screenshot({
      path: path.join(to, file.replace('.svg', '.png')),
      omitBackground: true,
    });
  }
  await browser.close();
})();
