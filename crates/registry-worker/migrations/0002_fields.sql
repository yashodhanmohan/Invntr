-- The field each instrument belongs to, for browsing. Set by an admin; new instruments start unsorted.
ALTER TABLE instruments ADD COLUMN field TEXT;

UPDATE instruments SET field = 'Mechanics, CAD and finite elements' WHERE name IN ('beam', 'bolt_joint', 'buckled_beam', 'channel2d', 'draft', 'drawing', 'elastica', 'fatigue', 'fea2d', 'fea3d', 'gear_train', 'hertz_contact', 'material', 'plate_bending', 'solid', 'spring_design', 'strip', 'surface_finish', 'torsion_shaft', 'truss2d');
UPDATE instruments SET field = 'Dynamics and control' WHERE name IN ('arm', 'bode_margins', 'dynamics', 'kalman_filter', 'lqr', 'modal_chain', 'pendulum', 'resonator', 'rigid_body_spin', 'servo_control', 'trajectory');
UPDATE instruments SET field = 'Waves, optics and circuits' WHERE name IN ('acoustics', 'antenna_array', 'circuit', 'diffraction', 'fiber_modes', 'filter_design', 'optics', 'thin_film', 'transducer', 'transmission_line');
UPDATE instruments SET field = 'Structural biology' WHERE name IN ('backbone_build', 'contact_map', 'elastic_network', 'hbond_find', 'kabsch_align', 'lddt_score', 'life', 'pdb_parse', 'plddt_analyze', 'protein_props', 'ramachandran', 'sasa', 'tm_score');
UPDATE instruments SET field = 'Mass spectrometry' WHERE name IN ('adduct_mass', 'charge_deconvolution', 'formula_from_mass', 'isotope_pattern', 'kendrick_defect', 'neutral_loss', 'peptide_fragments', 'protein_digest', 'resolving_power', 'spectral_match', 'spectrum_clean');
UPDATE instruments SET field = 'Genomics' WHERE name IN ('hardy_weinberg', 'kmer_spectrum', 'ld_stats', 'motif_scan', 'orf_codon', 'phylo_tree', 'primer_check', 'restriction_map', 'seq_align', 'variant_effect');
UPDATE instruments SET field = 'Chemistry' WHERE name IN ('arrhenius_fit', 'fingerprint_sim', 'gas_eos', 'huckel_mo', 'kinetics_fit', 'molecule', 'molecule3d', 'ph_speciation', 'potion', 'qsar_ridge', 'reaction_network', 'smiles_graph', 'stoich_balance', 'vle_flash');
UPDATE instruments SET field = 'Materials and crystals' WHERE name IN ('crystal_lattice', 'diffusion_solid');
UPDATE instruments SET field = 'Electrochemistry and batteries' WHERE name IN ('battery_ecm', 'nernst_cell');
UPDATE instruments SET field = 'Space and orbits' WHERE name IN ('orbit_kepler', 'orbit_transfer');
UPDATE instruments SET field = 'Measurement and data' WHERE name IN ('allan_deviation', 'calibration_curve', 'compare', 'control_chart', 'fit', 'hypothesis_test', 'measure', 'plot', 'spectrum_fft', 'uncertainty');
