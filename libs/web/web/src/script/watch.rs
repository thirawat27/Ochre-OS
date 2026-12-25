//! Changes of the tree for `MutationObserver` and custom elements, shadow
//! trees, and where elements are (the scripts' side is in `tree.js`).

use super::*;

/// A change that `tree.js` is told of.
pub(super) enum Change {
    /// The attribute and its old value.
    Attr(NodeId, String, Option<String>),
    /// The old text.
    Text(NodeId, String),
    Children {
        target: NodeId,
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        prev: Option<NodeId>,
        next: Option<NodeId>,
    },
}

/// Remember a change, if anyone wants to know.
pub(super) fn note(d: &mut Dom, change: impl FnOnce() -> Change) {
    d.lists.old = true;
    if d.watching {
        d.changes.push(change());
    }
}

/// Tell of the changes. Every function that changes the tree for a script ends with this.
pub(super) fn react(it: &mut Interp) -> Result<(), Ctl> {
    outdate(it);
    if dom(it).changes.is_empty() {
        return Ok(());
    }
    let mut all = Vec::new();
    for c in core::mem::take(&mut dom(it).changes) {
        let text = |s: Option<String>| s.map_or(Value::Null, |s| Value::str(&s));
        let none = Value::Null;
        let one = match c {
            Change::Attr(n, name, old) => {
                let empty = [it.new_array(Vec::new())?, it.new_array(Vec::new())?];
                let [a, r] = empty;
                vec![Value::Num(0.0), wrap(it, n)?, Value::str(&name), text(old), a, r, none.clone(), none]
            }
            Change::Text(n, old) => {
                let (a, r) = (it.new_array(Vec::new())?, it.new_array(Vec::new())?);
                vec![Value::Num(1.0), wrap(it, n)?, none.clone(), text(Some(old)), a, r, none.clone(), none]
            }
            Change::Children { target, added, removed, prev, next } => {
                let (a, r) = (wrap_list(it, added)?, wrap_list(it, removed)?);
                vec![Value::Num(2.0), wrap(it, target)?, none.clone(), none, a, r, wrap_opt(it, prev)?, wrap_opt(it, next)?]
            }
        };
        all.push(it.new_array(one)?);
    }
    let list = it.new_array(all)?;
    let f = dom(it).hooks.changed.clone();
    it.call(&f, Value::Undefined, vec![list])?;
    Ok(())
}

pub(super) fn install(it: &mut Interp, h: ObjId) {
    def(it, h, "watch", 1, |it, _, a, _| {
        dom(it).watching = arg(&a, 0).truthy();
        Ok(Value::Undefined)
    });
    def(it, h, "look", 1, |it, _, a, _| {
        dom(it).looking = arg(&a, 0).truthy();
        Ok(Value::Undefined)
    });
    def(it, h, "placed", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        Ok(Value::Bool(dom(it).rects.contains_key(&n)))
    });
    def(it, h, "element", 1, |it, _, a, _| {
        let name = text_arg(it, &a, 0)?;
        let n = create(it, NodeData::Element { name, attrs: Vec::new() })?;
        wrap(it, n)
    });
    // The elements in a subtree and its shadow trees that a script may have defined.
    def(it, h, "customs", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let d = dom(it);
        let (mut out, mut left) = (Vec::new(), vec![n]);
        while let Some(root) = left.pop() {
            for x in d.doc.descendants(root) {
                if d.doc.tag(x).is_some_and(|t| t.contains('-')) || d.doc.attr(x, "is").is_some() {
                    out.push(x);
                }
                left.extend(d.shadows.get(&x));
            }
        }
        wrap_list(it, out)
    });
    def(it, h, "shadow", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let s = create(it, NodeData::Document)?;
        let d = dom(it);
        d.shadows.insert(n, s);
        d.hosts.insert(s, n);
        d.dirty = true;
        wrap(it, s)
    });
    // The style sheets that a tree takes over, as elements.
    def(it, h, "takeOver", 2, |it, _, a, _| {
        let tree = node_of(it, &arg(&a, 0))?;
        let all = it.array_like(&arg(&a, 1))?;
        let all: Vec<NodeId> = all.iter().filter_map(|v| opt_node(it, v)).collect();
        let d = dom(it);
        d.sheets.extend(&all);
        d.adopted.insert(tree, all);
        d.dirty = true;
        Ok(Value::Undefined)
    });
    // A document that is not shown, as a fragment.
    def(it, h, "parse", 1, |it, _, a, _| {
        let html = it.to_string(&arg(&a, 0))?;
        check_nodes(it)?;
        room(it, html.len(), 0)?;
        let d = dom(it);
        let limits = Limits { max_nodes: (MAX_NODES - d.doc.nodes.len().min(MAX_NODES)).max(1), ..Limits::default() };
        let from = d.doc.nodes.len();
        let n = plant(d, subtree(&crate::parse_html(&html, &limits), 0, true));
        for s in from..d.doc.nodes.len() {
            if d.doc.is_element(s, "script") {
                d.started.insert(s);
            }
        }
        wrap(it, n)
    });
}

impl Dom {
    /// The children of a node as they are shown: a shadow tree takes the place of those of its
    /// element, which go into the slots.
    pub fn shown_children(&self, n: NodeId) -> Vec<NodeId> {
        if self.doc.is_element(n, "template") {
            return Vec::new();
        }
        if let Some(&s) = self.shadows.get(&n) {
            return self.doc.children(s).collect();
        }
        if !self.hosts.is_empty() && self.doc.is_element(n, "slot") {
            let mut root = n;
            while let Some(p) = self.doc.nodes[root].parent {
                root = p;
            }
            if let Some(&host) = self.hosts.get(&root) {
                let name = self.doc.attr(n, "name").unwrap_or("");
                // Of slots with one name only the first is filled.
                let first = self.doc.descendants(root).find(|&x| self.doc.is_element(x, "slot") && self.doc.attr(x, "name").unwrap_or("") == name);
                let fits = |c: &NodeId| match &self.doc.nodes[*c].data {
                    NodeData::Element { .. } => self.doc.attr(*c, "slot").unwrap_or("") == name,
                    NodeData::Text(_) => name.is_empty(),
                    _ => false,
                };
                let given: Vec<NodeId> = self.doc.children(host).filter(fits).collect();
                if first == Some(n) && !given.is_empty() {
                    return given;
                }
            }
        }
        self.doc.children(n).collect()
    }

    /// The root of the tree that a node is in.
    fn root(&self, mut n: NodeId) -> NodeId {
        while let Some(p) = self.doc.nodes[n].parent {
            n = p;
        }
        n
    }
}

/// Style sheets that are not for the whole page.
impl ScriptHost {
    /// The sheets of each shadow tree, by the root of the tree, as the marks that
    /// [`crate::css::scope`] uses.
    pub fn scopes(&self) -> BTreeMap<NodeId, String> {
        let d = self.seen();
        let sheets = |root: NodeId| {
            let own = d.doc.descendants(root).filter(|&n| d.doc.is_element(n, "style"));
            let all: Vec<String> = own.chain(d.adopted.get(&root).into_iter().flatten().copied()).map(|n| n.to_string()).collect();
            all.join(" ")
        };
        d.hosts.keys().map(|&root| (root, sheets(root))).filter(|s| !s.1.is_empty()).collect()
    }

    /// The marks of an element: the sheets for it, and those of the shadow tree that it has.
    pub fn marks<'a>(&self, scopes: &'a BTreeMap<NodeId, String>, n: NodeId) -> [Option<&'a str>; 2] {
        let d = self.seen();
        let of = |root: Option<&NodeId>| root.and_then(|r| scopes.get(r)).map(String::as_str);
        [of(Some(&d.root(n))), of(d.shadows.get(&n))]
    }

    /// Whether the sheet of a `style` element is not for the whole page.
    pub fn is_scoped(&self, style: NodeId) -> bool {
        let d = self.seen();
        if d.sheets.contains(&style) { !d.adopted.get(&0).is_some_and(|a| a.contains(&style)) } else { d.hosts.contains_key(&d.root(style)) }
    }
}

impl ScriptHost {
    /// See [`Dom::shown_children`].
    pub fn shown_children(&self, n: NodeId) -> Vec<NodeId> {
        self.seen().shown_children(n)
    }

    /// Whether an observer wants to hear of it when elements move.
    pub fn is_looking(&self) -> bool {
        self.seen().looking
    }

    /// Tell scripts where the elements are now (x, y, width and height in the window), after a
    /// layout or when the page was scrolled.
    pub fn placed(&mut self, rects: BTreeMap<NodeId, (i32, i32, i32, i32)>) {
        let d = self.dom();
        d.rects = rects;
        if d.looking {
            let f = d.hooks.looked.clone();
            self.call(&f, Vec::new());
        }
    }
}
