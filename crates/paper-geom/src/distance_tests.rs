use super::visit_nearest;

#[test]
fn finds_euclidean_seeds() {
    for size in [[9, 4], [4, 9], [5, 1], [1, 5]] {
        let [width, height] = size;
        let seeds = [1, width * height - 2];
        let score = |pixel: usize, site: usize| {
            (pixel % width).abs_diff(site % width).pow(2)
                + (pixel / width).abs_diff(site / width).pow(2)
        };
        let mut seen = 0;
        visit_nearest(
            size,
            |index| seeds.contains(&index),
            |index, seed| {
                assert!(seeds.contains(&seed));
                assert_eq!(
                    score(index, seed),
                    seeds.into_iter().map(|site| score(index, site)).min().unwrap()
                );
                seen += 1;
            },
        );
        assert_eq!(seen, width * height);
    }
}

#[test]
fn skips_empty_seeds() {
    visit_nearest([4, 3], |_| false, |_, _| unreachable!());
}
