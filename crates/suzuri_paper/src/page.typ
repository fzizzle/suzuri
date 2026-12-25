#set page(
  paper: "a4",
  margin: (left: 25mm, right: 20mm, top: 20mm, bottom: 22mm),
  footer: context align(center, text(8.5pt, fill: luma(90))[
    #foot · #counter(page).display() / #counter(page).final().first()
  ]),
)
#set text(font: "New Computer Modern", size: 11pt, fallback: true, hyphenate: false)
#set par(leading: 0.68em, spacing: 1.05em)
#set list(indent: 0.6em)
#set enum(indent: 0.6em)
#set table(stroke: 0.4pt + luma(150), inset: (x: 7pt, y: 5pt))
#show heading: set block(above: 1.5em, below: 0.8em)
#show heading.where(level: 1): set text(17pt)
#show heading.where(level: 2): set text(14pt)
#show heading.where(level: 3): set text(12pt)
#show heading.where(level: 4): set text(11pt)
#show table.cell.where(y: 0): set text(weight: "bold")
#show raw: set text(font: "DejaVu Sans Mono", size: 9pt)
#show link: it => it.body
#show quote.where(block: true): it => block(
  width: 100%,
  inset: (left: 9pt, y: 3pt),
  stroke: (left: 1.2pt + luma(150)),
  it.body,
)
#let horizontalrule = line(length: 100%, stroke: 0.4pt + luma(150))
#let endnote(number, contents) = [#super(number) #contents]
#let rule = 0.45pt + rgb("#a9adc4")
#let inline(name, width, height, depth) = box(
  baseline: depth * 1em,
  image(name, width: width * 1em, height: height * 1em),
)
#let shown(name, width, height, depth, ..number) = block(width: 100%, above: 1em, below: 1em, layout(size => {
  let marks = number.pos().map(it => [(#it)])
  let room = size.width - if marks.len() > 0 { 6em.to-absolute() } else { 0pt }
  let wanted = (width * 1em).to-absolute()
  align(center, image(name, width: calc.min(wanted, room)))
  marks.map(it => place(right + horizon, it)).join()
}))
#let gap(width) = box(width: width * 1em, height: 0.7em, stroke: (bottom: 0.6pt + luma(90)))
#let rules(rows) = {
  v(3mm, weak: true)
  for count in rows {
    block(breakable: false, above: 0pt, below: 0pt, {
      for _ in range(count) {
        block(width: 100%, height: 8mm, above: 0pt, below: 0pt, stroke: (bottom: rule))
      }
    })
  }
  v(6mm, weak: true)
}
