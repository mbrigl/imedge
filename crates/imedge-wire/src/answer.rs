//! The bound in bytes of an answer that holds a list a peer, a device, or a client fills, and the
//! way it is counted: the answer ends before the item that would take its JSON past
//! [`BYTES_AT_MOST`], with one item at least. The PHP-hub adapter ends an answer of the change
//! stream so, and the compat RPC a page of a walk, so that one bound and one count serve both.

use serde_json::Value;

/// The most bytes the JSON of one answer takes, where it holds more than one item: an answer
/// ends before the item that would take it past, and the caller reads on from the last item it
/// holds. 16 MiB keep an answer to about a quarter of a peer link's frame bound
/// (`FRAME_AT_MOST` of the PHP-hub adapter) and of the answer bound of `imedge rpc`. An item
/// larger than the bound goes out alone.
pub const BYTES_AT_MOST: usize = 16 * 1024 * 1024;

/// The items of `sized`, each with the bytes its JSON takes, in order up to the one that would
/// take an answer of `size` bytes without them past [`BYTES_AT_MOST`], but at least one, and the
/// bytes the answer of them takes. Each item after the first adds its comma. The sizes add up
/// saturating, so an item counted as `usize::MAX` ends the answer before it, or goes out alone,
/// as any item too large does. `sized` is read no further than the item that ends the answer.
pub fn within(
    mut size: usize,
    sized: impl IntoIterator<Item = (usize, Value)>,
) -> (Vec<Value>, usize) {
    let mut items = Vec::new();
    for (bytes, item) in sized {
        let more = bytes.saturating_add(usize::from(!items.is_empty()));
        if !items.is_empty() && size.saturating_add(more) > BYTES_AT_MOST {
            break;
        }
        size = size.saturating_add(more);
        items.push(item);
    }
    (items, size)
}

/// The bytes the JSON of `value` takes, counted as it is written, without a copy.
pub fn json_size(value: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Neither the counter nor the serialization of a `Value` fails; were one to, the item would
    // count as too large, ending the answer before it or going out alone, as the sizes add up
    // saturating.
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => count.0,
        Err(_) => usize::MAX,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn json_size_counts_the_bytes_serde_writes() {
        for value in [
            json!(null),
            json!("\u{1}\u{0}é"),
            json!([1, {"a": [true, "x"]}]),
        ] {
            assert_eq!(json_size(&value), serde_json::to_vec(&value).unwrap().len());
        }
    }

    #[test]
    fn an_answer_ends_before_the_item_that_would_pass_the_bound() {
        let item = json!("x".repeat(1_000));
        let bytes = json_size(&item);
        let (items, size) = within(2, std::iter::repeat_n((bytes, item), 20_000));
        let answer = Value::Array(items.clone());
        assert_eq!(json_size(&answer), size);
        assert!(size <= BYTES_AT_MOST);
        assert!(size + 1 + bytes > BYTES_AT_MOST);
        assert!(items.len() < 20_000);
    }

    #[test]
    fn an_item_larger_than_the_bound_goes_out_alone() {
        let huge = json!("x".repeat(BYTES_AT_MOST));
        let small = json!("y");
        let sized = [huge.clone(), small]
            .into_iter()
            .map(|item| (json_size(&item), item));
        let (items, size) = within(2, sized);
        assert_eq!(items, [huge]);
        assert!(size > BYTES_AT_MOST);
    }
}
