fn small(items: &[u32], limit: u32) -> Vec<u32> {
    let mut kept = Vec::new();
    for &x in items {
        if x <= limit {
            kept.push(x);
        }
    }
    kept
}

fn find(items: &[u32], key: u32) -> Option<usize> {
    let mut i = 0;
    while i < items.len() {
        if items[i] == key {
            return Some(i);
        }
        i += 2;
    }
    None
}

fn main() {
    println!("small below 5: {:?}", small(&[3, 5, 9], 5));
    println!("find 7: {:?}", find(&[4, 7, 9], 7));
}
