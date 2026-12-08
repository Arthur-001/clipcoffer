#[derive(Debug, Clone)]
pub struct SymbolEntry {
    pub glyph: String,
    pub name: String,
    pub category: String,
    pub keywords: String,
    pub is_emoji: bool,
}

pub const EMOJI_CATEGORIES: &[&str] = &[
    "All",
    "Smileys & Emotion",
    "People & Body",
    "Animals & Nature",
    "Food & Drink",
    "Travel & Places",
    "Activities",
    "Objects",
    "Symbols",
    "Flags",
];

pub const MATH_CATEGORIES: &[&str] = &[
    "All",
    "Operators",
    "Relations",
    "Greek",
    "Calculus",
    "Logic & Sets",
    "Geometry & Brackets",
    "Arrows",
    "Superscripts & Fractions",
];

struct StaticMath {
    glyph: &'static str,
    name: &'static str,
    category: &'static str,
    keywords: &'static str,
}

const MATH_SYMBOLS: &[StaticMath] = &[
    // Operators
    StaticMath { glyph: "±", name: "Plus-Minus", category: "Operators", keywords: "plus minus pm" },
    StaticMath { glyph: "∓", name: "Minus-Plus", category: "Operators", keywords: "minus plus mp" },
    StaticMath { glyph: "−", name: "Minus Sign", category: "Operators", keywords: "minus subtract" },
    StaticMath { glyph: "×", name: "Multiplication", category: "Operators", keywords: "times multiply cross" },
    StaticMath { glyph: "÷", name: "Division", category: "Operators", keywords: "divide obelus" },
    StaticMath { glyph: "·", name: "Middle Dot", category: "Operators", keywords: "dot product multiply" },
    StaticMath { glyph: "∗", name: "Asterisk Operator", category: "Operators", keywords: "convolution star asterisk" },
    StaticMath { glyph: "∘", name: "Ring Operator (Composition)", category: "Operators", keywords: "compose composition ring circle" },
    StaticMath { glyph: "∙", name: "Bullet Operator", category: "Operators", keywords: "bullet dot" },
    StaticMath { glyph: "⊕", name: "Direct Sum / XOR", category: "Operators", keywords: "oplus direct sum xor" },
    StaticMath { glyph: "⊖", name: "Circled Minus", category: "Operators", keywords: "ominus circled minus" },
    StaticMath { glyph: "⊗", name: "Tensor Product", category: "Operators", keywords: "otimes tensor product" },
    StaticMath { glyph: "⊘", name: "Circled Division Slash", category: "Operators", keywords: "oslash circled divide" },
    StaticMath { glyph: "⊙", name: "Circled Dot Operator", category: "Operators", keywords: "odot hadamard product" },
    StaticMath { glyph: "√", name: "Square Root", category: "Operators", keywords: "sqrt square root radical" },
    StaticMath { glyph: "∛", name: "Cube Root", category: "Operators", keywords: "cube root cbrt" },
    StaticMath { glyph: "∜", name: "Fourth Root", category: "Operators", keywords: "fourth root" },
    StaticMath { glyph: "∞", name: "Infinity", category: "Operators", keywords: "infinity inf endless" },
    StaticMath { glyph: "°", name: "Degree", category: "Operators", keywords: "degree angle celsius fahrenheit" },
    StaticMath { glyph: "‰", name: "Per Mille", category: "Operators", keywords: "permille thousand" },
    StaticMath { glyph: "‱", name: "Basis Point (Per Ten Thousand)", category: "Operators", keywords: "basis point permyriad" },
    StaticMath { glyph: "′", name: "Prime", category: "Operators", keywords: "prime derivative feet minutes" },
    StaticMath { glyph: "″", name: "Double Prime", category: "Operators", keywords: "double prime inches seconds" },
    StaticMath { glyph: "‴", name: "Triple Prime", category: "Operators", keywords: "triple prime third derivative" },
    StaticMath { glyph: "‖", name: "Double Vertical Line (Norm)", category: "Operators", keywords: "norm parallel double bar" },
    StaticMath { glyph: "‼", name: "Double Factorial", category: "Operators", keywords: "double factorial" },
    // Relations
    StaticMath { glyph: "≠", name: "Not Equal", category: "Relations", keywords: "not equal neq !=" },
    StaticMath { glyph: "≈", name: "Approximately Equal", category: "Relations", keywords: "approx roughly about" },
    StaticMath { glyph: "≉", name: "Not Almost Equal", category: "Relations", keywords: "not approx" },
    StaticMath { glyph: "≃", name: "Asymptotically Equal", category: "Relations", keywords: "simeq asymptotic" },
    StaticMath { glyph: "≅", name: "Congruent / Isomorphic", category: "Relations", keywords: "congruent isomorphic cong" },
    StaticMath { glyph: "≇", name: "Neither Approximately Nor Equal", category: "Relations", keywords: "not congruent" },
    StaticMath { glyph: "≡", name: "Identical / Congruent", category: "Relations", keywords: "equivalent congruent mod" },
    StaticMath { glyph: "≢", name: "Not Identical", category: "Relations", keywords: "not equivalent" },
    StaticMath { glyph: "≔", name: "Colon Equals (Defined As)", category: "Relations", keywords: "define assignment colon equals" },
    StaticMath { glyph: "≕", name: "Equals Colon", category: "Relations", keywords: "equals colon" },
    StaticMath { glyph: "≜", name: "Delta Equal To (Defined As)", category: "Relations", keywords: "triangle equal defined as" },
    StaticMath { glyph: "≤", name: "Less Than or Equal", category: "Relations", keywords: "leq <= less equal" },
    StaticMath { glyph: "≥", name: "Greater Than or Equal", category: "Relations", keywords: "geq >= greater equal" },
    StaticMath { glyph: "≪", name: "Much Less Than", category: "Relations", keywords: "much less" },
    StaticMath { glyph: "≫", name: "Much Greater Than", category: "Relations", keywords: "much greater" },
    StaticMath { glyph: "≺", name: "Precedes", category: "Relations", keywords: "precedes order" },
    StaticMath { glyph: "≻", name: "Succeeds", category: "Relations", keywords: "succeeds order" },
    StaticMath { glyph: "≼", name: "Precedes or Equal", category: "Relations", keywords: "precedes equal" },
    StaticMath { glyph: "≽", name: "Succeeds or Equal", category: "Relations", keywords: "succeeds equal" },
    StaticMath { glyph: "∼", name: "Tilde Operator (Similar)", category: "Relations", keywords: "similar distributed tilde" },
    StaticMath { glyph: "∝", name: "Proportional To", category: "Relations", keywords: "proportional" },
    StaticMath { glyph: "⊥", name: "Perpendicular / Orthogonal", category: "Relations", keywords: "perpendicular orthogonal bottom" },
    StaticMath { glyph: "∥", name: "Parallel To", category: "Relations", keywords: "parallel" },
    StaticMath { glyph: "∦", name: "Not Parallel To", category: "Relations", keywords: "not parallel" },
    StaticMath { glyph: "⊢", name: "Right Tack (Proves)", category: "Relations", keywords: "turnstile proves derives" },
    StaticMath { glyph: "⊨", name: "Models (Entails)", category: "Relations", keywords: "models entails true" },
    // Greek
    StaticMath { glyph: "α", name: "Alpha", category: "Greek", keywords: "alpha greek" },
    StaticMath { glyph: "β", name: "Beta", category: "Greek", keywords: "beta greek" },
    StaticMath { glyph: "γ", name: "Gamma", category: "Greek", keywords: "gamma greek" },
    StaticMath { glyph: "δ", name: "Delta (lower)", category: "Greek", keywords: "delta greek" },
    StaticMath { glyph: "ε", name: "Epsilon", category: "Greek", keywords: "epsilon greek" },
    StaticMath { glyph: "ϵ", name: "Lunate Epsilon", category: "Greek", keywords: "varepsilon epsilon greek" },
    StaticMath { glyph: "ζ", name: "Zeta", category: "Greek", keywords: "zeta greek" },
    StaticMath { glyph: "η", name: "Eta", category: "Greek", keywords: "eta greek" },
    StaticMath { glyph: "θ", name: "Theta", category: "Greek", keywords: "theta angle greek" },
    StaticMath { glyph: "ϑ", name: "Theta Symbol (vartheta)", category: "Greek", keywords: "vartheta theta greek" },
    StaticMath { glyph: "ι", name: "Iota", category: "Greek", keywords: "iota greek" },
    StaticMath { glyph: "κ", name: "Kappa", category: "Greek", keywords: "kappa greek" },
    StaticMath { glyph: "λ", name: "Lambda", category: "Greek", keywords: "lambda wavelength greek" },
    StaticMath { glyph: "μ", name: "Mu", category: "Greek", keywords: "mu micro mean greek" },
    StaticMath { glyph: "ν", name: "Nu", category: "Greek", keywords: "nu frequency greek" },
    StaticMath { glyph: "ξ", name: "Xi", category: "Greek", keywords: "xi greek" },
    StaticMath { glyph: "π", name: "Pi", category: "Greek", keywords: "pi 3.14 circle greek" },
    StaticMath { glyph: "ϖ", name: "Pi Symbol (varpi)", category: "Greek", keywords: "varpi pi greek" },
    StaticMath { glyph: "ρ", name: "Rho", category: "Greek", keywords: "rho density greek" },
    StaticMath { glyph: "ϱ", name: "Rho Symbol (varrho)", category: "Greek", keywords: "varrho rho greek" },
    StaticMath { glyph: "σ", name: "Sigma (lower)", category: "Greek", keywords: "sigma std dev greek" },
    StaticMath { glyph: "ς", name: "Final Sigma", category: "Greek", keywords: "varsigma sigma greek" },
    StaticMath { glyph: "τ", name: "Tau", category: "Greek", keywords: "tau torque greek" },
    StaticMath { glyph: "υ", name: "Upsilon", category: "Greek", keywords: "upsilon greek" },
    StaticMath { glyph: "φ", name: "Phi", category: "Greek", keywords: "phi golden ratio greek" },
    StaticMath { glyph: "ϕ", name: "Phi Symbol (varphi)", category: "Greek", keywords: "varphi phi greek" },
    StaticMath { glyph: "χ", name: "Chi", category: "Greek", keywords: "chi squared greek" },
    StaticMath { glyph: "ψ", name: "Psi", category: "Greek", keywords: "psi wave greek" },
    StaticMath { glyph: "ω", name: "Omega (lower)", category: "Greek", keywords: "omega angular greek" },
    StaticMath { glyph: "Γ", name: "Gamma (upper)", category: "Greek", keywords: "capital gamma greek" },
    StaticMath { glyph: "Δ", name: "Delta (upper)", category: "Greek", keywords: "capital delta change difference greek" },
    StaticMath { glyph: "Θ", name: "Theta (upper)", category: "Greek", keywords: "capital theta big theta greek" },
    StaticMath { glyph: "Λ", name: "Lambda (upper)", category: "Greek", keywords: "capital lambda greek" },
    StaticMath { glyph: "Ξ", name: "Xi (upper)", category: "Greek", keywords: "capital xi greek" },
    StaticMath { glyph: "Π", name: "Pi (upper)", category: "Greek", keywords: "capital pi product greek" },
    StaticMath { glyph: "Σ", name: "Sigma (upper)", category: "Greek", keywords: "capital sigma sum greek" },
    StaticMath { glyph: "Υ", name: "Upsilon (upper)", category: "Greek", keywords: "capital upsilon greek" },
    StaticMath { glyph: "Φ", name: "Phi (upper)", category: "Greek", keywords: "capital phi flux greek" },
    StaticMath { glyph: "Ψ", name: "Psi (upper)", category: "Greek", keywords: "capital psi greek" },
    StaticMath { glyph: "Ω", name: "Omega (upper)", category: "Greek", keywords: "capital omega ohm resistance greek" },
    // Calculus
    StaticMath { glyph: "∂", name: "Partial Derivative", category: "Calculus", keywords: "partial derivative del" },
    StaticMath { glyph: "∇", name: "Nabla / Gradient", category: "Calculus", keywords: "nabla gradient divergence curl del" },
    StaticMath { glyph: "∆", name: "Increment (Laplace)", category: "Calculus", keywords: "increment laplacian delta" },
    StaticMath { glyph: "∫", name: "Integral", category: "Calculus", keywords: "integral integrate calculus" },
    StaticMath { glyph: "∬", name: "Double Integral", category: "Calculus", keywords: "double integral surface" },
    StaticMath { glyph: "∭", name: "Triple Integral", category: "Calculus", keywords: "triple integral volume" },
    StaticMath { glyph: "∮", name: "Contour Integral", category: "Calculus", keywords: "contour closed integral" },
    StaticMath { glyph: "∯", name: "Surface Integral", category: "Calculus", keywords: "surface closed integral" },
    StaticMath { glyph: "∰", name: "Volume Integral", category: "Calculus", keywords: "volume closed integral" },
    StaticMath { glyph: "∑", name: "Summation", category: "Calculus", keywords: "sum summation sigma series" },
    StaticMath { glyph: "∏", name: "N-ary Product", category: "Calculus", keywords: "product pi series" },
    StaticMath { glyph: "∐", name: "N-ary Coproduct", category: "Calculus", keywords: "coproduct" },
    StaticMath { glyph: "ℏ", name: "Reduced Planck Constant (hbar)", category: "Calculus", keywords: "hbar planck quantum" },
    StaticMath { glyph: "ℓ", name: "Script Small L", category: "Calculus", keywords: "ell length liters" },
    StaticMath { glyph: "℘", name: "Weierstrass Elliptic P", category: "Calculus", keywords: "power set weierstrass" },
    StaticMath { glyph: "ℜ", name: "Real Part", category: "Calculus", keywords: "real part complex Re" },
    StaticMath { glyph: "ℑ", name: "Imaginary Part", category: "Calculus", keywords: "imaginary part complex Im" },
    StaticMath { glyph: "ℵ", name: "Aleph (Cardinality)", category: "Calculus", keywords: "aleph null infinity cardinality" },
    StaticMath { glyph: "ⅆ", name: "Differential d", category: "Calculus", keywords: "differential dx" },
    // Logic & Sets
    StaticMath { glyph: "∈", name: "Element Of", category: "Logic & Sets", keywords: "in element member set" },
    StaticMath { glyph: "∉", name: "Not an Element Of", category: "Logic & Sets", keywords: "not in element set" },
    StaticMath { glyph: "∋", name: "Contains as Member", category: "Logic & Sets", keywords: "contains member" },
    StaticMath { glyph: "∌", name: "Does Not Contain as Member", category: "Logic & Sets", keywords: "not contains" },
    StaticMath { glyph: "∅", name: "Empty Set", category: "Logic & Sets", keywords: "empty null set" },
    StaticMath { glyph: "⊂", name: "Proper Subset", category: "Logic & Sets", keywords: "subset set" },
    StaticMath { glyph: "⊄", name: "Not a Subset", category: "Logic & Sets", keywords: "not subset" },
    StaticMath { glyph: "⊃", name: "Proper Superset", category: "Logic & Sets", keywords: "superset set" },
    StaticMath { glyph: "⊆", name: "Subset or Equal", category: "Logic & Sets", keywords: "subset equal set" },
    StaticMath { glyph: "⊈", name: "Neither Subset Nor Equal", category: "Logic & Sets", keywords: "not subset equal" },
    StaticMath { glyph: "⊇", name: "Superset or Equal", category: "Logic & Sets", keywords: "superset equal set" },
    StaticMath { glyph: "⊊", name: "Subset Not Equal", category: "Logic & Sets", keywords: "strict subset" },
    StaticMath { glyph: "∪", name: "Union", category: "Logic & Sets", keywords: "union cup set" },
    StaticMath { glyph: "∩", name: "Intersection", category: "Logic & Sets", keywords: "intersection cap set" },
    StaticMath { glyph: "⋃", name: "N-ary Union", category: "Logic & Sets", keywords: "big union" },
    StaticMath { glyph: "⋂", name: "N-ary Intersection", category: "Logic & Sets", keywords: "big intersection" },
    StaticMath { glyph: "∖", name: "Set Minus", category: "Logic & Sets", keywords: "set minus difference" },
    StaticMath { glyph: "∀", name: "For All", category: "Logic & Sets", keywords: "for all universal quantifier" },
    StaticMath { glyph: "∃", name: "There Exists", category: "Logic & Sets", keywords: "exists existential quantifier" },
    StaticMath { glyph: "∄", name: "Does Not Exist", category: "Logic & Sets", keywords: "not exists" },
    StaticMath { glyph: "¬", name: "Logical NOT", category: "Logic & Sets", keywords: "not negation logic" },
    StaticMath { glyph: "∧", name: "Logical AND", category: "Logic & Sets", keywords: "and conjunction logic" },
    StaticMath { glyph: "∨", name: "Logical OR", category: "Logic & Sets", keywords: "or disjunction logic" },
    StaticMath { glyph: "⋀", name: "N-ary Logical AND", category: "Logic & Sets", keywords: "big and" },
    StaticMath { glyph: "⋁", name: "N-ary Logical OR", category: "Logic & Sets", keywords: "big or" },
    StaticMath { glyph: "⊻", name: "XOR", category: "Logic & Sets", keywords: "xor exclusive or" },
    StaticMath { glyph: "⊼", name: "NAND", category: "Logic & Sets", keywords: "nand" },
    StaticMath { glyph: "⊽", name: "NOR", category: "Logic & Sets", keywords: "nor" },
    StaticMath { glyph: "⊤", name: "True (Top)", category: "Logic & Sets", keywords: "top true tautology" },
    StaticMath { glyph: "∴", name: "Therefore", category: "Logic & Sets", keywords: "therefore proof" },
    StaticMath { glyph: "∵", name: "Because", category: "Logic & Sets", keywords: "because since proof" },
    StaticMath { glyph: "∎", name: "Q.E.D. (End of Proof)", category: "Logic & Sets", keywords: "qed tombstone proof" },
    StaticMath { glyph: "ℕ", name: "Natural Numbers", category: "Logic & Sets", keywords: "natural numbers N set" },
    StaticMath { glyph: "ℤ", name: "Integers", category: "Logic & Sets", keywords: "integers Z set" },
    StaticMath { glyph: "ℚ", name: "Rational Numbers", category: "Logic & Sets", keywords: "rational numbers Q set" },
    StaticMath { glyph: "ℝ", name: "Real Numbers", category: "Logic & Sets", keywords: "real numbers R set" },
    StaticMath { glyph: "ℂ", name: "Complex Numbers", category: "Logic & Sets", keywords: "complex numbers C set" },
    StaticMath { glyph: "ℍ", name: "Quaternions", category: "Logic & Sets", keywords: "quaternions H" },
    StaticMath { glyph: "ℙ", name: "Primes / Probability", category: "Logic & Sets", keywords: "primes probability P" },
    StaticMath { glyph: "𝔽", name: "Finite Field", category: "Logic & Sets", keywords: "field F" },
    // Geometry & Brackets
    StaticMath { glyph: "∠", name: "Angle", category: "Geometry & Brackets", keywords: "angle geometry" },
    StaticMath { glyph: "∡", name: "Measured Angle", category: "Geometry & Brackets", keywords: "measured angle" },
    StaticMath { glyph: "∢", name: "Spherical Angle", category: "Geometry & Brackets", keywords: "spherical angle" },
    StaticMath { glyph: "∟", name: "Right Angle", category: "Geometry & Brackets", keywords: "right angle 90" },
    StaticMath { glyph: "△", name: "Triangle", category: "Geometry & Brackets", keywords: "triangle symmetric difference" },
    StaticMath { glyph: "□", name: "Square / D'Alembertian", category: "Geometry & Brackets", keywords: "square box modal" },
    StaticMath { glyph: "◊", name: "Diamond / Lozenge", category: "Geometry & Brackets", keywords: "diamond modal" },
    StaticMath { glyph: "⟨", name: "Left Angle Bracket (Bra)", category: "Geometry & Brackets", keywords: "langle bra inner product" },
    StaticMath { glyph: "⟩", name: "Right Angle Bracket (Ket)", category: "Geometry & Brackets", keywords: "rangle ket inner product" },
    StaticMath { glyph: "⌊", name: "Left Floor", category: "Geometry & Brackets", keywords: "lfloor floor" },
    StaticMath { glyph: "⌋", name: "Right Floor", category: "Geometry & Brackets", keywords: "rfloor floor" },
    StaticMath { glyph: "⌈", name: "Left Ceiling", category: "Geometry & Brackets", keywords: "lceil ceil ceiling" },
    StaticMath { glyph: "⌉", name: "Right Ceiling", category: "Geometry & Brackets", keywords: "rceil ceil ceiling" },
    StaticMath { glyph: "⟦", name: "Left White Square Bracket", category: "Geometry & Brackets", keywords: "double bracket semantic" },
    StaticMath { glyph: "⟧", name: "Right White Square Bracket", category: "Geometry & Brackets", keywords: "double bracket semantic" },
    // Arrows
    StaticMath { glyph: "→", name: "Right Arrow", category: "Arrows", keywords: "right arrow to maps" },
    StaticMath { glyph: "←", name: "Left Arrow", category: "Arrows", keywords: "left arrow from" },
    StaticMath { glyph: "↑", name: "Up Arrow", category: "Arrows", keywords: "up arrow" },
    StaticMath { glyph: "↓", name: "Down Arrow", category: "Arrows", keywords: "down arrow" },
    StaticMath { glyph: "↔", name: "Left-Right Arrow", category: "Arrows", keywords: "left right arrow bidirectional" },
    StaticMath { glyph: "↕", name: "Up-Down Arrow", category: "Arrows", keywords: "up down arrow" },
    StaticMath { glyph: "↗", name: "North-East Arrow", category: "Arrows", keywords: "nearrow increasing" },
    StaticMath { glyph: "↘", name: "South-East Arrow", category: "Arrows", keywords: "searrow decreasing" },
    StaticMath { glyph: "⇒", name: "Implies (Right Double)", category: "Arrows", keywords: "implies right double arrow" },
    StaticMath { glyph: "⇐", name: "Implied By (Left Double)", category: "Arrows", keywords: "left double arrow" },
    StaticMath { glyph: "⇔", name: "If and Only If (iff)", category: "Arrows", keywords: "iff equivalent double arrow" },
    StaticMath { glyph: "↦", name: "Maps To", category: "Arrows", keywords: "maps to function arrow" },
    StaticMath { glyph: "↪", name: "Hooked Right Arrow (Injection)", category: "Arrows", keywords: "hook arrow injection" },
    StaticMath { glyph: "⟶", name: "Long Right Arrow", category: "Arrows", keywords: "long right arrow" },
    StaticMath { glyph: "⟵", name: "Long Left Arrow", category: "Arrows", keywords: "long left arrow" },
    StaticMath { glyph: "⟷", name: "Long Left-Right Arrow", category: "Arrows", keywords: "long bidirectional" },
    StaticMath { glyph: "⟹", name: "Long Right Double Arrow", category: "Arrows", keywords: "long implies" },
    StaticMath { glyph: "⟺", name: "Long Double Bidirectional", category: "Arrows", keywords: "long iff" },
    StaticMath { glyph: "⇌", name: "Equilibrium Harpoons", category: "Arrows", keywords: "equilibrium reversible chemistry" },
    StaticMath { glyph: "⇄", name: "Rightwards Over Leftwards", category: "Arrows", keywords: "bidirectional arrows" },
    // Superscripts & Fractions
    StaticMath { glyph: "⁰", name: "Superscript 0", category: "Superscripts & Fractions", keywords: "power 0 superscript" },
    StaticMath { glyph: "¹", name: "Superscript 1", category: "Superscripts & Fractions", keywords: "power 1 superscript" },
    StaticMath { glyph: "²", name: "Squared (Superscript 2)", category: "Superscripts & Fractions", keywords: "squared power 2 superscript" },
    StaticMath { glyph: "³", name: "Cubed (Superscript 3)", category: "Superscripts & Fractions", keywords: "cubed power 3 superscript" },
    StaticMath { glyph: "⁴", name: "Superscript 4", category: "Superscripts & Fractions", keywords: "power 4 superscript" },
    StaticMath { glyph: "⁵", name: "Superscript 5", category: "Superscripts & Fractions", keywords: "power 5 superscript" },
    StaticMath { glyph: "⁶", name: "Superscript 6", category: "Superscripts & Fractions", keywords: "power 6 superscript" },
    StaticMath { glyph: "⁷", name: "Superscript 7", category: "Superscripts & Fractions", keywords: "power 7 superscript" },
    StaticMath { glyph: "⁸", name: "Superscript 8", category: "Superscripts & Fractions", keywords: "power 8 superscript" },
    StaticMath { glyph: "⁹", name: "Superscript 9", category: "Superscripts & Fractions", keywords: "power 9 superscript" },
    StaticMath { glyph: "⁺", name: "Superscript Plus", category: "Superscripts & Fractions", keywords: "plus superscript" },
    StaticMath { glyph: "⁻", name: "Superscript Minus", category: "Superscripts & Fractions", keywords: "negative power superscript" },
    StaticMath { glyph: "ⁿ", name: "Superscript n", category: "Superscripts & Fractions", keywords: "power n superscript" },
    StaticMath { glyph: "ⁱ", name: "Superscript i", category: "Superscripts & Fractions", keywords: "power i superscript" },
    StaticMath { glyph: "₀", name: "Subscript 0", category: "Superscripts & Fractions", keywords: "sub 0 subscript" },
    StaticMath { glyph: "₁", name: "Subscript 1", category: "Superscripts & Fractions", keywords: "sub 1 subscript" },
    StaticMath { glyph: "₂", name: "Subscript 2", category: "Superscripts & Fractions", keywords: "sub 2 subscript" },
    StaticMath { glyph: "₃", name: "Subscript 3", category: "Superscripts & Fractions", keywords: "sub 3 subscript" },
    StaticMath { glyph: "₄", name: "Subscript 4", category: "Superscripts & Fractions", keywords: "sub 4 subscript" },
    StaticMath { glyph: "₅", name: "Subscript 5", category: "Superscripts & Fractions", keywords: "sub 5 subscript" },
    StaticMath { glyph: "₆", name: "Subscript 6", category: "Superscripts & Fractions", keywords: "sub 6 subscript" },
    StaticMath { glyph: "₇", name: "Subscript 7", category: "Superscripts & Fractions", keywords: "sub 7 subscript" },
    StaticMath { glyph: "₈", name: "Subscript 8", category: "Superscripts & Fractions", keywords: "sub 8 subscript" },
    StaticMath { glyph: "₉", name: "Subscript 9", category: "Superscripts & Fractions", keywords: "sub 9 subscript" },
    StaticMath { glyph: "ᵢ", name: "Subscript i", category: "Superscripts & Fractions", keywords: "sub i subscript" },
    StaticMath { glyph: "ⱼ", name: "Subscript j", category: "Superscripts & Fractions", keywords: "sub j subscript" },
    StaticMath { glyph: "ₖ", name: "Subscript k", category: "Superscripts & Fractions", keywords: "sub k subscript" },
    StaticMath { glyph: "ₙ", name: "Subscript n", category: "Superscripts & Fractions", keywords: "sub n subscript" },
    StaticMath { glyph: "ₓ", name: "Subscript x", category: "Superscripts & Fractions", keywords: "sub x subscript" },
    StaticMath { glyph: "½", name: "One Half", category: "Superscripts & Fractions", keywords: "1/2 half fraction" },
    StaticMath { glyph: "⅓", name: "One Third", category: "Superscripts & Fractions", keywords: "1/3 third fraction" },
    StaticMath { glyph: "⅔", name: "Two Thirds", category: "Superscripts & Fractions", keywords: "2/3 thirds fraction" },
    StaticMath { glyph: "¼", name: "One Quarter", category: "Superscripts & Fractions", keywords: "1/4 quarter fraction" },
    StaticMath { glyph: "¾", name: "Three Quarters", category: "Superscripts & Fractions", keywords: "3/4 quarters fraction" },
    StaticMath { glyph: "⅕", name: "One Fifth", category: "Superscripts & Fractions", keywords: "1/5 fifth fraction" },
    StaticMath { glyph: "⅛", name: "One Eighth", category: "Superscripts & Fractions", keywords: "1/8 eighth fraction" },
];

fn emoji_group_name(g: emojis::Group) -> &'static str {
    match g {
        emojis::Group::SmileysAndEmotion => "Smileys & Emotion",
        emojis::Group::PeopleAndBody => "People & Body",
        emojis::Group::AnimalsAndNature => "Animals & Nature",
        emojis::Group::FoodAndDrink => "Food & Drink",
        emojis::Group::TravelAndPlaces => "Travel & Places",
        emojis::Group::Activities => "Activities",
        emojis::Group::Objects => "Objects",
        emojis::Group::Symbols => "Symbols",
        emojis::Group::Flags => "Flags",
    }
}

pub fn search_emojis(query: &str, category: &str, limit: usize) -> Vec<SymbolEntry> {
    let q = query.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    for e in emojis::iter() {
        let cat = emoji_group_name(e.group());
        if category != "All" && cat != category {
            continue;
        }
        let name = e.name();
        let shortcode = e.shortcode().unwrap_or("");
        if !q.is_empty() {
            let matches_name = name.to_ascii_lowercase().contains(&q);
            let matches_sc = shortcode.to_ascii_lowercase().contains(&q);
            let matches_glyph = e.as_str() == q;
            if !matches_name && !matches_sc && !matches_glyph {
                continue;
            }
        }
        out.push(SymbolEntry {
            glyph: e.as_str().to_string(),
            name: name.to_string(),
            category: cat.to_string(),
            keywords: shortcode.to_string(),
            is_emoji: true,
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

pub fn search_math_symbols(query: &str, category: &str) -> Vec<SymbolEntry> {
    let q = query.trim().to_ascii_lowercase();
    MATH_SYMBOLS
        .iter()
        .filter(|m| category == "All" || m.category == category)
        .filter(|m| {
            if q.is_empty() {
                return true;
            }
            m.name.to_ascii_lowercase().contains(&q)
                || m.keywords.to_ascii_lowercase().contains(&q)
                || m.glyph == q
        })
        .map(|m| SymbolEntry {
            glyph: m.glyph.to_string(),
            name: m.name.to_string(),
            category: m.category.to_string(),
            keywords: m.keywords.to_string(),
            is_emoji: false,
        })
        .collect()
}
