//! A course that nobody ever gave: forty notes in four folders, in English and in French, and for
//! the cost of a key six hundred with twenty thousand formulas.

/// The folder, the name, and the text.
pub const NOTES: [(&str, &str, &str); 40] = [
    (
        "Structures",
        "Beams 1",
        "# Beams 1\n\n## The rod\n\n**a.** A steel rod of section $S$ is pulled by a force $F$. Find how stiff it is.\n\n## Answer\n\nThe force over the lengthening is\n\n$$k = \\frac{F}{u} = \\frac{ES}{L}$$\n",
    ),
    (
        "Structures",
        "Beams 2",
        "# Beams 2\n\n## The cantilever\n\n**a.** Show that the largest deflection of the cantilever stands at its free end.\n\n$$v_{\\max} = \\frac{P L^{3}}{3 E I}$$\n\n**b.** Where is the bending moment zero?\n",
    ),
    (
        "Structures",
        "Beams 3",
        "# Beams 3\n\n## Three supports\n\n**a.** Is the beam on three supports statically determinate?\n\n**b.** Compute the reaction at the middle support.\n\n$$R_B = \\frac{5 q L}{4}$$\n",
    ),
    (
        "Structures",
        "Sections",
        "# Sections\n\n## The rectangle\n\nThe second moment of area of the rectangle, about the axis through its middle, is\n\n$$I_z = \\int_{-h/2}^{h/2} b\\, y^2 \\, dy = \\frac{b h^3}{12}$$\n\n## The hollow box\n\nThe hollow box is as stiff as the flanges are far apart.\n",
    ),
    (
        "Structures",
        "Shafts",
        "# Shafts\n\n## Torsion\n\nThe shaft turns under a torque. Compute the angle of twist at its end.\n\n$$\\theta = \\frac{T L}{G J}, \\qquad J = \\frac{\\pi d^4}{32}$$\n",
    ),
    (
        "Structures",
        "Tanks",
        "# Tanks\n\n## Hoop stress\n\nThe thin tank is under an inner pressure. Give the hoop stress.\n\n$$\\sigma_{\\theta\\theta} = \\frac{p R}{e}$$\n\n## The thick wall\n\nIn a thick wall the stress falls towards the outside.\n",
    ),
    (
        "Structures",
        "Trusses",
        "# Trusses\n\n## Unit load\n\nThe truss is loaded at its middle node. Find the displacement by the unit load theorem.\n\n$$\\delta = \\sum_i \\frac{N_i \\, n_i \\, L_i}{E S}$$\n",
    ),
    (
        "Structures",
        "Heated rods",
        "# Heated rods\n\nThe rod is held at both ends and heated by $\\Delta T$. Find the thermal stress.\n\n$$\\sigma = -E \\alpha \\, \\Delta T$$\n",
    ),
    (
        "Structures",
        "Laminates",
        "# Laminates\n\n## Symmetry\n\nThe laminate is symmetric. Show that its coupling matrix is zero.\n\n$$B_{ij} = \\frac{1}{2} \\sum_{k=1}^{n} Q_{ij}^{(k)} (z_k^2 - z_{k-1}^2) = 0$$\n",
    ),
    (
        "Structures",
        "Columns",
        "# Columns\n\n## Buckling\n\nA column that is too slender buckles before it yields. Compute the critical load of a hinged one.\n\n$$P_c = \\frac{\\pi^2 E I}{L^2}$$\n",
    ),
    (
        "Fluids",
        "Viscosity",
        "# Viscosity\n\n## Two plates\n\nBetween two plates the fluid moves with the upper one. Deduce the shear stress on the wall.\n\n$$\\tau_w = \\mu \\left. \\frac{\\partial u}{\\partial y} \\right|_{y=0} = \\frac{\\mu V}{h}$$\n",
    ),
    (
        "Fluids",
        "Pipes",
        "# Pipes\n\n## Reynolds\n\nIs the flow in the pipe turbulent? Compute the Reynolds number.\n\n$$\\mathrm{Re} = \\frac{\\rho \\, U D}{\\mu}$$\n\n## Losses\n\nThe pressure falls along the pipe in proportion to its length.\n",
    ),
    (
        "Fluids",
        "Bernoulli",
        "# Bernoulli\n\nAlong a streamline the head does not change.\n\n$$p + \\frac{1}{2} \\rho v^2 + \\rho g z = c$$\n\nCompute the speed at the throat of the venturi.\n",
    ),
    (
        "Fluids",
        "Drag",
        "# Drag\n\n## A falling ball\n\nThe ball falls until its weight and the drag are equal. Compute the speed at which it stops gaining speed.\n\n$$F = 6 \\pi \\mu r v$$\n",
    ),
    (
        "Fluids",
        "Boundary layer",
        "# Boundary layer\n\nThe boundary layer grows with the square root of the distance from the leading edge.\n\n$$\\delta(x) = 5 \\sqrt{\\frac{\\nu x}{U}}$$\n",
    ),
    (
        "Fluids",
        "Buoyancy",
        "# Buoyancy\n\nA body in a fluid is pushed up by the weight of the fluid that it moved aside.\n",
    ),
    (
        "Heat",
        "Walls",
        "# Walls\n\n## Two layers\n\nThe wall loses heat through two layers. Find the flux.\n\n$$\\begin{aligned} q &= -\\lambda \\frac{dT}{dx} \\\\ &= \\frac{T_1 - T_2}{\\frac{e_1}{\\lambda_1} + \\frac{e_2}{\\lambda_2}} \\end{aligned}$$\n",
    ),
    (
        "Heat",
        "Fins",
        "# Fins\n\n## The long fin\n\nThe fin is so long that its tip is as cold as the air. Compute what it gives away.\n\n$$T(x) - T_a = (T_0 - T_a) e^{-m x}$$\n",
    ),
    (
        "Heat",
        "Radiation",
        "# Radiation\n\nA black body gives away heat with the fourth power of its temperature.\n\n$$M = \\sigma T^4$$\n",
    ),
    (
        "Heat",
        "Exchangers",
        "# Exchangers\n\nIn counterflow the cold side may leave warmer than the hot side leaves.\n",
    ),
    (
        "Vibrations",
        "One mass",
        "# One mass\n\n## Free\n\nThe mass on its spring is let go. Justify that its own frequency is\n\n$$\\omega_0 = \\sqrt{\\frac{k}{m}}$$\n\n## Damped\n\nWith a small damper the free oscillation dies out slowly.\n\n$$x(t) = X e^{-\\xi \\omega_0 t} \\cos(\\omega_d t + \\varphi)$$\n",
    ),
    (
        "Vibrations",
        "Pendulum",
        "# Pendulum\n\nWrite the equation of motion of the pendulum for small angles.\n\n$$\\ddot{\\theta} + \\frac{g}{\\ell}\\,\\theta = 0$$\n",
    ),
    (
        "Vibrations",
        "Two masses",
        "# Two masses\n\n## Modes\n\nIn the first mode both masses go the same way, in the other one they go apart.\n\n$$\\det(K - \\omega^2 M) = 0$$\n",
    ),
    (
        "Vibrations",
        "Resonance",
        "# Resonance\n\nAt resonance only the damper holds the amplitude.\n",
    ),
    (
        "Vibrations",
        "Strings",
        "# Strings\n\nA string that is held at both ends sings at whole multiples of its lowest tone.\n\n$$f_n = \\frac{n}{2 L} \\sqrt{\\frac{T}{\\mu}}$$\n",
    ),
    (
        "Chance",
        "Bayes",
        "# Bayes\n\n## The test\n\nThe test for the illness is positive. Find the probability of being ill, by the rule of Bayes.\n\n$$P(M \\mid T) = \\frac{P(T \\mid M)\\, P(M)}{P(T)}$$\n",
    ),
    (
        "Chance",
        "Waiting",
        "# Waiting\n\nThe waiting time follows an exponential law. Compute its mean.\n\n$$E[X] = \\int_0^{\\infty} x \\, \\lambda e^{-\\lambda x} \\, dx = \\frac{1}{\\lambda}$$\n",
    ),
    (
        "Chance",
        "Dice",
        "# Dice\n\nTwo dice are thrown. How often is their sum seven?\n\n| Sum | How often |\n|---|---|\n| seven | 6 of 36 |\n| twelve | 1 of 36 |\n",
    ),
    (
        "Chance",
        "Urns",
        "# Urns\n\nThe urn has three red marbles and two green ones. Two are drawn, and none is put back.\n",
    ),
    (
        "Chance",
        "Normal law",
        "# Normal law\n\nTwo thirds of all values lie within one deviation of the average.\n",
    ),
    (
        "Structures",
        "Poutres",
        "# Poutres\n\n## Console\n\n**a.** Montrer que la flèche est la plus grande à l'extrémité libre de la console.\n\n**b.** Calculer l'effort tranchant.\n\n$$T(x) = P$$\n",
    ),
    (
        "Structures",
        "Contraintes",
        "# Contraintes\n\n## Cercle de Mohr\n\nTracer le cercle de Mohr et donner les contraintes principales.\n",
    ),
    (
        "Structures",
        "Portiques",
        "# Portiques\n\nLes nœuds du portique sont rigides. Combien de degrés de liberté nodaux restent-ils ?\n",
    ),
    (
        "Fluids",
        "Écoulements",
        "# Écoulements\n\nL'écoulement est incompressible et permanent. Écrire la conservation de la masse.\n\n$$\\nabla \\cdot v = 0$$\n",
    ),
    (
        "Heat",
        "Chaleur",
        "# Chaleur\n\nLa conductivité du matériau dépend de la température.\n",
    ),
    (
        "Chance",
        "Hasard",
        "# Hasard\n\nCalculer l'espérance et la variance de la loi binomiale.\n\n$$V(X) = n p (1 - p)$$\n",
    ),
    (
        "Structures",
        "Welds",
        "# Welds\n\nThe weld fails along its throat, and not along its leg.\n",
    ),
    (
        "Structures",
        "Bolts",
        "# Bolts\n\nA bolt that was tightened well carries hardly any of the load that changes.\n",
    ),
    (
        "Heat",
        "Gases",
        "# Gases\n\nThe piston is let go slowly, so that the pressure falls while the temperature stays.\n\n$$p V = n R T$$\n",
    ),
    (
        "Vibrations",
        "Balancing",
        "# Balancing\n\nThe wheel shakes because its middle is not where its weight is.\n",
    ),
];

/// Notes about nothing, whose formulas are made of the same letters, so that many are nearly what
/// is asked for, with the invented course among them.
#[allow(dead_code)]
pub fn large_course(notes: usize, formulas: usize) -> Vec<(String, String, String)> {
    const THINGS: [&str; 8] = [
        "crane", "bridge", "engine", "valve", "wing", "gear", "turbine", "mast",
    ];
    const DOINGS: [&str; 6] = [
        "carries the snow",
        "is painted from outside",
        "turns with the wind",
        "gets longer",
        "is cut in halves",
        "hums at night",
    ];
    let mut dice = 7u32;
    let mut roll = move |sides: usize| {
        dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (dice >> 16) as usize % sides
    };
    let mut made = 0;
    let mut all = NOTES
        .map(|(folder, name, text)| (folder.to_string(), name.to_string(), text.to_string()))
        .to_vec();
    let others = notes.saturating_sub(all.len());
    for note in 0..others {
        let mut text = format!("# Case {note}\n\n");
        while made < formulas * (note + 1) / others {
            let [a, b, c] =
                [(); 3].map(|()| ["E", "S", "L", "M", "I", "h", "q", "F", "T", "k"][roll(10)]);
            let (number, power) = (roll(90) + 13, roll(4) + 2);
            let formula = match made % 6 {
                0 => format!("{a}_{{{number}}} = \\frac{{{b} {c}^{power}}}{{{number} E I}}"),
                1 => format!(
                    "\\sigma_{{{number}}} = \\frac{{{a}}}{{{b}}} + \\frac{{{b} y}}{{{number} {c}}}"
                ),
                2 => format!(
                    "\\begin{{aligned}} {a} &= \\int_0^L {b}(x) \\, dx \\\\ &= {number} {c} L^{power} \\end{{aligned}}"
                ),
                3 => format!(
                    "\\varepsilon_{{x}} = \\frac{{\\partial u}}{{\\partial x}} - {number} \\alpha {a}"
                ),
                4 => format!(
                    "\\sqrt{{{a}^2 + {number} {b}^2}} \\leq \\frac{{\\sigma_e}}{{{number}}}"
                ),
                _ => format!("{a}(x) = {number} {b} \\left( x - \\frac{{{c}}}{{{power}}} \\right)"),
            };
            text += &format!(
                "The {} of case {number} {}, and the {} beside it {}.\n\n$${formula}$$\n\n",
                THINGS[roll(8)],
                DOINGS[roll(6)],
                THINGS[roll(8)],
                DOINGS[roll(6)],
            );
            made += 1;
        }
        all.push(("Cases".into(), format!("Case {note}"), text));
    }
    all
}

/// A few files beside the notes, by folder and name.
#[allow(dead_code)]
pub fn files() -> Vec<(String, String)> {
    let file = |folder: &str, name: String| (folder.to_string(), name);
    let settings = (0..=120).map(|setting| format!("fin-{setting:03}.svg"));
    let sheets = (1..=6).flat_map(|sheet| {
        [
            ("Structures", format!("Weld TD {sheet}.pdf")),
            ("Heat", format!("Calorimeter TD {sheet}.pdf")),
        ]
    });
    let loads = (0..=60).map(|load| format!("weld-{load}.svg"));
    let photos = (1..=12).map(|photo| format!("calorimeter {photo}.jpg"));
    [
        file("Heat", "Fin efficiency.pdf".into()),
        file("Heat", "Calorimeter readings.csv".into()),
    ]
    .into_iter()
    .chain(sheets.map(|(folder, name)| file(folder, name)))
    .chain(settings.map(|name| file("Heat/Fin temperature", name)))
    .chain(loads.map(|name| file("Structures/Weld under load", name)))
    .chain(photos.map(|name| file("Heat/Photos", name)))
    .collect()
}

/// Files that are no notes, by folder and name: seven of ten are the pictures of a diagram, one for
/// each setting of it.
#[allow(dead_code)]
pub fn many_files(count: usize) -> Vec<(String, String)> {
    const SETTINGS: usize = 120;
    const THINGS: [&str; 8] = [
        "crane", "bridge", "kiln", "valve", "wing", "gear", "turbine", "mast",
    ];
    const KINDS: [(&str, &str); 4] = [
        ("sheet", "pdf"),
        ("photo", "jpg"),
        ("table", "csv"),
        ("answers", "txt"),
    ];
    (0..count)
        .map(|file| {
            if file % 10 < 7 {
                let picture = file / 10 * 7 + file % 10;
                let (diagram, setting) = (picture / SETTINGS, picture % SETTINGS);
                let thing = THINGS[diagram % 8];
                (
                    format!("Cases/diagrams {diagram}"),
                    format!("{thing}-{setting:03}.svg"),
                )
            } else {
                let (kind, ending) = KINDS[file % 4];
                let (one, other) = (THINGS[file % 8], THINGS[file / 8 % 8]);
                (
                    format!("Cases/{one}"),
                    format!("{other} {kind} from {}{}.{ending}", letters(file), one),
                )
            }
        })
        .collect()
}

/// Not a number, by which files would be of one kind.
#[allow(dead_code)]
fn letters(mut number: usize) -> String {
    let mut letters = String::new();
    while number > 0 {
        letters.push((b'a' + (number % 26) as u8) as char);
        number /= 26;
    }
    letters
}
