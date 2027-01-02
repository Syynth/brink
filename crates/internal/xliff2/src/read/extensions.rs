use quick_xml::Reader;
use quick_xml::events::Event;
use quick_xml::events::attributes::Attributes;

use crate::error::Xliff2Error;
use crate::model::extensions::{ExtensionAttribute, ExtensionElement, ExtensionNode, Extensions};

/// Collect an unknown attribute into extension storage.
/// Stores the full qualified name (e.g. `my:attr`, `xmlns:mtc`) as-is for round-trip fidelity.
pub fn collect_ext_attribute(key: &str, val: &str, ext: &mut Extensions) {
    if let Some(pos) = key.find(':') {
        let ns = &key[..pos];
        let local = &key[pos + 1..];
        ext.attributes.push(ExtensionAttribute {
            namespace: ns.to_owned(),
            local_name: local.to_owned(),
            value: val.to_owned(),
        });
    }
    // Non-namespaced unknown attributes are silently ignored (per XLIFF spec,
    // extension attributes must be namespace-qualified).
}

/// Read a full extension element (Start event already consumed) into extensions.
pub fn read_ext_element_into(
    local_name: &str,
    attrs: &Attributes,
    reader: &mut Reader<&[u8]>,
    ext: &mut Extensions,
) -> Result<(), Xliff2Error> {
    let element = read_ext_element(local_name, attrs, reader)?;
    ext.elements.push(element);
    Ok(())
}

/// Collect an empty extension element into extensions.
pub fn collect_empty_ext_element(
    local_name: &str,
    attrs: &Attributes,
    ext: &mut Extensions,
) -> Result<(), Xliff2Error> {
    ext.elements.push(empty_ext_element(local_name, attrs)?);
    Ok(())
}

/// An extension element without content.
pub fn empty_ext_element(
    local_name: &str,
    attrs: &Attributes,
) -> Result<ExtensionElement, Xliff2Error> {
    Ok(ExtensionElement {
        namespace: String::new(),
        local_name: local_name.to_owned(),
        attributes: read_ext_attrs(attrs)?,
        children: Vec::new(),
    })
}

fn read_ext_element(
    local_name: &str,
    attrs: &Attributes,
    reader: &mut Reader<&[u8]>,
) -> Result<ExtensionElement, Xliff2Error> {
    let attributes = read_ext_attrs(attrs)?;
    let children = read_ext_nodes(reader)?;

    Ok(ExtensionElement {
        namespace: String::new(),
        local_name: local_name.to_owned(),
        attributes,
        children,
    })
}

/// Read everything up to the end of the element whose start was just read.
fn read_ext_nodes(reader: &mut Reader<&[u8]>) -> Result<Vec<ExtensionNode>, Xliff2Error> {
    let mut children = Vec::new();

    loop {
        match reader.read_event()? {
            Event::Text(e) => {
                // Merge adjacent text nodes (e.g. when XML comments between
                // text are dropped, the surrounding text events should coalesce).
                push_ext_text(&mut children, &e.decode()?);
            }
            // quick-xml 0.39 emits entity references (`&amp;`, `&#65;`, …) as
            // standalone events; resolve and merge them into the surrounding text.
            Event::GeneralRef(e) => {
                push_ext_text(&mut children, &super::resolve_general_ref(&e)?);
            }
            Event::CData(e) => {
                let text = std::str::from_utf8(&e)?.to_owned();
                if !text.is_empty() {
                    children.push(ExtensionNode::CData(text));
                }
            }
            Event::Start(e) => {
                let child_name = super::raw_name(&e);
                let child = read_ext_element(&child_name, &e.attributes(), reader)?;
                children.push(ExtensionNode::Element(child));
            }
            Event::Empty(e) => {
                let child_name = super::raw_name(&e);
                let child = empty_ext_element(&child_name, &e.attributes())?;
                children.push(ExtensionNode::Element(child));
            }
            Event::End(_) => break,
            Event::Eof => return Err(Xliff2Error::UnexpectedEof),
            _ => {}
        }
    }

    Ok(children)
}

/// Read what is inside an inline element that should be empty. Spaces alone
/// don't count.
pub fn read_stray_content(
    reader: &mut Reader<&[u8]>,
    ext: &mut Extensions,
) -> Result<(), Xliff2Error> {
    let nodes = read_ext_nodes(reader)?;
    let blank =
        |node: &ExtensionNode| matches!(node, ExtensionNode::Text(t) if t.trim().is_empty());
    if !nodes.iter().all(blank) {
        ext.content = nodes;
    }
    Ok(())
}

/// Append `text` to the extension children, merging into a trailing text node so
/// that adjacent text and resolved entity references coalesce into one node.
fn push_ext_text(children: &mut Vec<ExtensionNode>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(ExtensionNode::Text(prev)) = children.last_mut() {
        prev.push_str(text);
    } else {
        children.push(ExtensionNode::Text(text.to_owned()));
    }
}

fn read_ext_attrs(attrs: &Attributes) -> Result<Vec<(String, String)>, Xliff2Error> {
    let mut result = Vec::new();
    for attr in attrs.clone() {
        let attr = attr?;
        let key = std::str::from_utf8(attr.key.as_ref())?.to_owned();
        let val = std::str::from_utf8(&attr.value)?.to_owned();
        // Preserve xmlns declarations for round-trip fidelity
        result.push((key, val));
    }
    Ok(result)
}
